//! `mobius query type-at FILE:LINE:COL [--json]` (spec §19): the type of
//! the innermost expression or binding at a position.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mobius_diagnostics::{FileDiagnostics, Severity, json_string, span_json};

use crate::report::{self, Reporter};
use crate::shown;

const NO_RESULT: &str = ",\"query\":\"type-at\",\"result\":null";

fn usage(msg: &str, rep: &mut Reporter, code: &str) -> ExitCode {
    usage_for(None, msg, rep, code)
}

/// A usage error; `query` names the query asked for, when there is one.
fn usage_for(query: Option<&str>, msg: &str, rep: &mut Reporter, code: &str) -> ExitCode {
    if rep.json {
        rep.error(code, msg);
        let q = query.map_or_else(|| "null".to_string(), json_string);
        rep.finish("query", false, &format!(",\"query\":{q},\"result\":null"));
    } else {
        eprintln!(
            "mobius: {}\n\nUsage: mobius query type-at <file>:<line>:<col> [--json]",
            shown(msg)
        );
    }
    ExitCode::from(2)
}

pub fn query(args: &[String]) -> ExitCode {
    let mut rep = Reporter::new(args.iter().any(|a| a == "--json"));
    let mut rest = Vec::new();
    for a in args {
        match a.as_str() {
            "--json" => {}
            s if s.starts_with('-') => {
                return usage(&format!("unknown option `{s}`"), &mut rep, report::USAGE);
            }
            s => rest.push(s),
        }
    }
    match rest.as_slice() {
        ["type-at", pos] => type_at(pos, &mut rep),
        ["type-at", ..] => usage_for(
            Some("type-at"),
            "`type-at` takes one position, `<file>:<line>:<col>`",
            &mut rep,
            report::USAGE,
        ),
        [q @ ("defs" | "callers"), ..] => usage_for(
            Some(q),
            &format!("`mobius query {q}` is not implemented yet (M2); M1 has `type-at`"),
            &mut rep,
            report::UNSUPPORTED,
        ),
        [q, ..] => usage(
            &format!("unknown query `{q}`; M1 has `type-at`"),
            &mut rep,
            report::USAGE,
        ),
        [] => usage(
            "`query` needs a query, e.g. `type-at`",
            &mut rep,
            report::USAGE,
        ),
    }
}

/// `file:line:col`, with 1-based line and column.
fn parse_pos(pos: &str) -> Option<(&str, usize, usize)> {
    let mut it = pos.rsplitn(3, ':');
    let col = it.next()?.parse().ok().filter(|&n| n > 0)?;
    let line = it.next()?.parse().ok().filter(|&n| n > 0)?;
    let file = it.next().filter(|f| !f.is_empty())?;
    Some((file, line, col))
}

/// The byte offset of 1-based `line` and `col` (in Unicode scalar values;
/// one past the last character of the line is allowed), or `None`.
fn offset_of(src: &str, line: usize, col: usize) -> Option<usize> {
    // Line breaks are `\n`, `\r\n` and a lone `\r`, as in the lexer.
    let b = src.as_bytes();
    let mut start = 0;
    for _ in 1..line {
        let i = (start..b.len()).find(|&i| b[i] == b'\n' || b[i] == b'\r')?;
        start = if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
            i + 2
        } else {
            i + 1
        };
    }
    let end = src[start..]
        .find(['\n', '\r'])
        .map_or(src.len(), |n| start + n);
    let text = &src[start..end];
    if col == text.chars().count() + 1 {
        return Some(end);
    }
    text.char_indices().nth(col - 1).map(|(i, _)| start + i)
}

/// The package directory whose `src/` holds `file`, if any.
fn package_of(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.join("mobius.toml").is_file() && file.starts_with(d.join("src")) {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

fn type_at(pos: &str, rep: &mut Reporter) -> ExitCode {
    let Some((path, line, col)) = parse_pos(pos) else {
        return usage_for(
            Some("type-at"),
            &format!(
                "`{pos}` is not a position; write `<file>:<line>:<col>`, e.g. `src/main.mob:3:9`"
            ),
            rep,
            report::USAGE,
        );
    };
    let fail = |rep: &mut Reporter, code: &str, msg: &str, exit: u8| {
        rep.error(code, msg);
        rep.finish("query", false, NO_RESULT);
        ExitCode::from(exit)
    };
    let canon = match std::fs::canonicalize(path) {
        Ok(p) if p.is_file() => p,
        Ok(_) => {
            return fail(
                rep,
                report::IO,
                &format!("cannot read {path}: not a regular file"),
                2,
            );
        }
        Err(e) => return fail(rep, report::IO, &format!("cannot read {path}: {e}"), 2),
    };
    let mut sources = match package_of(&canon) {
        Some(dir) => match mobius_check::load_package(&dir) {
            Ok(s) => s,
            Err(e) => return fail(rep, report::IO, &e, 2),
        },
        None => Vec::new(),
    };
    let module = sources
        .iter()
        .position(|s| std::fs::canonicalize(&s.path).is_ok_and(|p| p == canon));
    let module = match module {
        Some(m) => m,
        // A lone file resolves only std imports, as in `mobius check`.
        None => {
            let too_big = std::fs::metadata(&canon).is_ok_and(|m| m.len() > crate::MAX_FILE_BYTES);
            if too_big {
                return fail(
                    rep,
                    report::IO,
                    &format!("{path} is larger than {} MiB", crate::MAX_FILE_BYTES >> 20),
                    2,
                );
            }
            let src = match std::fs::read(&canon).map(String::from_utf8) {
                Ok(Ok(s)) => s,
                Ok(Err(_)) => {
                    return fail(
                        rep,
                        report::IO,
                        &format!("{path} is not UTF-8 (spec §1.1)"),
                        2,
                    );
                }
                Err(e) => return fail(rep, report::IO, &format!("cannot read {path}: {e}"), 2),
            };
            sources = vec![mobius_check::ModuleSource {
                path: String::new(),
                package: String::new(),
                name: String::new(),
                src,
            }];
            0
        }
    };
    let src = sources[module].src.clone();
    let Some(offset) = offset_of(&src, line, col) else {
        return fail(
            rep,
            report::NOT_FOUND,
            &format!("{path} has no line {line}, column {col}"),
            1,
        );
    };
    let r = mobius_check::type_at(&sources, module, offset);
    let errors = r
        .check
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count()
        + r.check.dropped;
    let fd = FileDiagnostics {
        path,
        src: &src,
        diagnostics: &r.check.diagnostics,
        dropped: r.check.dropped,
    };
    match r.found {
        Some((span, ty)) => {
            if rep.json {
                // Diagnostics are listed but do not stop the answer.
                rep.files(path, std::slice::from_ref(&fd), errors);
                rep.finish(
                    "query",
                    true,
                    &format!(
                        ",\"query\":\"type-at\",\"result\":{{\"file\":{},\"span\":{},\"type\":{}}}",
                        json_string(path),
                        span_json(&src, &span),
                        json_string(&ty)
                    ),
                );
            } else {
                println!("{}", shown(&ty));
            }
            ExitCode::SUCCESS
        }
        None => {
            rep.files(path, std::slice::from_ref(&fd), errors);
            let why = if !r.typed {
                " (the file has syntax errors, so it is not type checked)"
            } else {
                ""
            };
            fail(
                rep,
                report::NOT_FOUND,
                &format!("no typed expression at {path}:{line}:{col}{why}"),
                1,
            )
        }
    }
}
