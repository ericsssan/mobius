//! Mobius compiler: `mobius-check`.
//!
//! M1 slices 1 and 2: a file is parsed (lexical and syntax diagnostics plus
//! the counts of spec §20.2); a file without syntax errors then gets name
//! resolution and type checking for functions, `let`/`var` and
//! ints/bools/strings (`typeck`), then move and borrow checking (`moves`,
//! spec §7.1–§7.6).

mod aliases;
mod layouts;
mod modules;
mod moves;
mod typeck;

use mobius_diagnostics::{Counts, Diagnostic, Span};
use mobius_syntax::{SyntaxKind, SyntaxNode};

/// Name of this compiler component.
pub const COMPONENT: &str = "check";

pub struct CheckResult {
    pub diagnostics: Vec<Diagnostic>,
    pub counts: Counts,
    /// Errors found but not stored (see `mobius_diagnostics::MAX_STORED`).
    pub dropped: usize,
}

pub use modules::ModuleSource;

/// Check one source file on its own: only std imports resolve.
pub fn check_source(src: &str) -> CheckResult {
    let parse = mobius_syntax::parse(src);
    let root = parse.syntax();
    let counts = count(&root);
    let mut diagnostics = parse.diagnostics;
    if diagnostics.is_empty() && parse.dropped == 0 {
        let source = ModuleSource {
            path: String::new(),
            package: String::new(),
            name: String::new(),
            src: String::new(),
        };
        let (pkg, mut imports) = modules::resolve(std::slice::from_ref(&source), &[root]);
        // A lone file has no module name of its own to validate.
        imports[0].retain(|d| d.code != "E1506");
        diagnostics = check_module(&pkg, 0, std::mem::take(&mut imports[0]), false).0;
    }
    CheckResult {
        diagnostics,
        counts,
        dropped: parse.dropped,
    }
}

/// Check every module of a package (spec §15). Results are in the order of
/// `sources`. A module with syntax errors gets only those; the others are
/// checked against what its declarations say.
pub fn check_package(sources: &[ModuleSource]) -> Vec<CheckResult> {
    let parses: Vec<_> = sources
        .iter()
        .map(|s| mobius_syntax::parse(&s.src))
        .collect();
    let roots: Vec<SyntaxNode> = parses.iter().map(|p| p.syntax()).collect();
    let (pkg, imports) = modules::resolve(sources, &roots);
    let mut dups = duplicate_tests(sources, &roots);
    let mut results: Vec<CheckResult> = parses
        .into_iter()
        .zip(imports)
        .enumerate()
        .map(|(i, (parse, imports))| {
            let counts = count(&roots[i]);
            let mut diagnostics = parse.diagnostics;
            if diagnostics.is_empty() && parse.dropped == 0 {
                diagnostics = check_module(&pkg, i, imports, false).0;
            }
            CheckResult {
                diagnostics,
                counts,
                dropped: parse.dropped,
            }
        })
        .collect();
    for (i, d) in dups.drain(..) {
        results[i].diagnostics.push(d);
        results[i]
            .diagnostics
            .sort_by_key(|d| (d.span.start, d.span.end));
    }
    results
}

/// E1807 on every `test` whose name an earlier test of the package already
/// has (spec §17): `mobius test` selects and reports tests by name.
fn duplicate_tests(sources: &[ModuleSource], roots: &[SyntaxNode]) -> Vec<(usize, Diagnostic)> {
    use mobius_syntax::SyntaxKind as K;
    let mut seen: std::collections::HashMap<String, (usize, usize)> = Default::default();
    let mut out = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        for t in root.children().filter(|c| c.kind() == K::TEST_DECL) {
            let Some(tok) = t
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| matches!(t.kind(), K::STRING | K::RAW_STRING))
            else {
                continue;
            };
            // Compare decoded names: `"a"` and `"\u{61}"` are one name.
            let name = format!("{:?}", mobius_syntax::test_name(&t));
            let r = tok.text_range();
            let span = usize::from(r.start())..usize::from(r.end());
            match seen.get(&name) {
                Some(&(m, line)) => out.push((
                    i,
                    Diagnostic::error("E1807", format!("two tests named {name}"), span).with_note(
                        format!(
                            "the first is at {}:{line}; test names must be unique in a package (spec §17)",
                            sources[m].path
                        ),
                    ),
                )),
                None => {
                    let line = sources[i].src[..span.start].matches('\n').count() + 1;
                    seen.insert(name, (i, line));
                }
            }
        }
    }
    out
}

fn check_module(
    pkg: &modules::Pkg,
    i: usize,
    mut d: Vec<Diagnostic>,
    record_types: bool,
) -> (Vec<Diagnostic>, Vec<(Span, String)>) {
    let (mut t, mut facts) = typeck::check_module(pkg, i, record_types, &Default::default());
    let (mut ownership, checked_reads) = moves::check(pkg, i, &facts);
    if !checked_reads.is_empty() {
        // Recheck ownership with the types established by the verified reads,
        // including copy facts for locals initialized from those reads.
        (t, facts) = typeck::check_module(pkg, i, record_types, &checked_reads);
        ownership = moves::check(pkg, i, &facts).0;
    }
    let writes: std::collections::HashSet<Span> = (t.iter())
        .filter(|d| d.code == "E0301")
        .map(|d| d.span.clone())
        .collect();
    ownership.retain(|m| {
        // Keep the type checker's more specific diagnostic when both passes
        // reject the same return expression.
        !facts.hidden_exprs.contains(&m.span)
            && !(m.code == "E0301" && writes.contains(&m.span))
            && !(m.code == "E0401"
                && t.iter().any(|d| {
                    d.code == m.code && d.span.start >= m.span.start && d.span.end <= m.span.end
                }))
    });
    d.extend(t);
    d.extend(ownership);
    d.extend_from_slice(pkg.layout_diagnostics(i));
    d.extend(pkg.expansion_diagnostics(i));
    let types = std::mem::take(&mut facts.types);
    d.sort_by_key(|d| (d.span.start, d.span.end));
    (d, types)
}

/// What `mobius query type-at` found (spec §19).
pub struct TypeAt {
    /// The diagnostics of the queried module.
    pub check: CheckResult,
    /// The innermost typed expression or binding containing the offset,
    /// and its type; `None` when there is none or the module does not parse.
    pub found: Option<(Span, String)>,
    /// False when the module has syntax errors and was not type checked.
    pub typed: bool,
}

/// The type at byte `offset` of module `module` of a package. A lone file
/// is a one-module package with an empty path and name.
pub fn type_at(sources: &[ModuleSource], module: usize, offset: usize) -> TypeAt {
    let parses: Vec<_> = sources
        .iter()
        .map(|s| mobius_syntax::parse(&s.src))
        .collect();
    let roots: Vec<SyntaxNode> = parses.iter().map(|p| p.syntax()).collect();
    let (pkg, mut imports) = modules::resolve(sources, &roots);
    let mut imports = std::mem::take(&mut imports[module]);
    if sources[module].path.is_empty() {
        imports.retain(|d| d.code != "E1506");
    }
    let parse = &parses[module];
    let counts = count(&roots[module]);
    let mut found = None;
    let mut diagnostics = parse.diagnostics.clone();
    let typed = diagnostics.is_empty() && parse.dropped == 0;
    if typed {
        let (d, types) = check_module(&pkg, module, imports, true);
        diagnostics = d;
        // The last record of a span wins: it has the type from context
        // (an integer literal passed as `i32` is `i32`).
        found = types
            .into_iter()
            .rev()
            .filter(|(s, _)| s.start <= offset && offset < s.end)
            .min_by_key(|(s, _)| s.end - s.start);
    }
    TypeAt {
        check: CheckResult {
            diagnostics,
            counts,
            dropped: parse.dropped,
        },
        found,
        typed,
    }
}

/// Read a package from its directory: the name from `mobius.toml`'s
/// `[package]` table, and every `.mob` file under `src/`, in path order.
pub fn load_package(dir: &std::path::Path) -> Result<Vec<ModuleSource>, String> {
    let manifest = dir.join("mobius.toml");
    let text = std::fs::read_to_string(&manifest)
        .map_err(|e| format!("cannot read {}: {e}", manifest.display()))?;
    let name = manifest_name(&text)
        .ok_or_else(|| format!("{}: no `name` in `[package]`", manifest.display()))?;
    let src = dir.join("src");
    let mut out = Vec::new();
    walk(&src, &name, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// `name = "..."` in the `[package]` table.
fn manifest_name(text: &str) -> Option<String> {
    let mut in_pkg = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_pkg = line == "[package]";
        } else if in_pkg {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "name" {
                    let v = v.trim();
                    return v
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .map(str::to_string);
                }
            }
        }
    }
    None
}

/// Larger source files are refused.
const MAX_FILE_BYTES: u64 = 16 << 20;

fn walk(dir: &std::path::Path, package: &str, out: &mut Vec<ModuleSource>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        // Symlinks are not followed: a package is the files under `src/`.
        let ft = entry
            .file_type()
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let fname = entry.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            // A `.` in a directory name would read as a package separator;
            // keep it visible as an invalid name (E1506).
            walk(
                &path,
                &format!("{package}.{}", fname.replace('.', "-")),
                out,
            )?;
        } else if ft.is_file() {
            let Some(name) = fname.strip_suffix(".mob") else {
                continue;
            };
            let meta = entry
                .metadata()
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if meta.len() > MAX_FILE_BYTES {
                return Err(format!(
                    "{} is larger than {} MiB",
                    path.display(),
                    MAX_FILE_BYTES >> 20
                ));
            }
            let bytes =
                std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let src = String::from_utf8(bytes)
                .map_err(|_| format!("{} is not UTF-8 (spec §1.1)", path.display()))?;
            out.push(ModuleSource {
                path: path.display().to_string(),
                package: package.to_string(),
                name: name.to_string(),
                src,
            });
        }
    }
    Ok(())
}

/// Panic sites (`!` unwraps and calls of `panic`, `todo`, `unimplemented`)
/// and `catch` sites.
fn count(root: &SyntaxNode) -> Counts {
    let mut c = Counts::default();
    for node in root.descendants() {
        match node.kind() {
            SyntaxKind::UNWRAP_EXPR => c.panic_sites += 1,
            SyntaxKind::CATCH_EXPR => c.catch_sites += 1,
            SyntaxKind::CALL_EXPR => {
                let callee = node.first_child();
                if let Some(callee) = callee.filter(|n| n.kind() == SyntaxKind::PATH_EXPR) {
                    let text = callee.text().to_string();
                    if matches!(text.trim(), "panic" | "todo" | "unimplemented") {
                        c.panic_sites += 1;
                    }
                }
            }
            _ => {}
        }
    }
    c
}

#[cfg(test)]
mod alias_tests;
#[cfg(test)]
mod borrows_tests;
#[cfg(test)]
mod caps_tests;
#[cfg(test)]
mod impls_tests;
#[cfg(test)]
mod modules_tests;
#[cfg(test)]
mod moves_tests;
#[cfg(test)]
mod operands_tests;
#[cfg(test)]
mod patterns_tests;
#[cfg(test)]
mod places_tests;
#[cfg(test)]
mod reject_set_tests;
#[cfg(test)]
mod spec_rule_tests;
#[cfg(test)]
mod std_tests;
#[cfg(test)]
mod typeck_tests;
#[cfg(test)]
mod types_tests;
#[cfg(test)]
mod values_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_sites() {
        let r = check_source(
            "fn parse(s: i32) !i32 = s\nfn load() !i32 = 1\nfn f(x: i32, s: i32) !i32 {\n    let a = load()!\n    let b = parse(s) catch 0\n    todo()\n    panic(\"no\")\n    a.b()!\n}\n",
        );
        assert!(r.diagnostics.is_empty());
        assert_eq!(
            r.counts,
            Counts {
                panic_sites: 4,
                catch_sites: 1,
                native_calls: 0
            }
        );
    }
}
