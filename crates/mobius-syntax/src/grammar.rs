//! The Mobius grammar (spec §2), as a hand-written recursive-descent and
//! Pratt parser with error recovery.

use mobius_diagnostics::{Applicability, Diagnostic, Edit};

use crate::SyntaxKind::{self, *};
use crate::parser::{CompletedMarker, Parser};

// ---------------------------------------------------------------- helpers

fn is_assign_op(k: SyntaxKind) -> bool {
    matches!(k, EQ | PLUS_EQ | MINUS_EQ | STAR_EQ | SLASH_EQ | PERCENT_EQ)
}

/// Tokens that are binary operators (or `=`), which may not start a line (spec §1.3).
fn is_leading_binop(k: SyntaxKind) -> bool {
    matches!(
        k,
        PLUS | MINUS
            | STAR
            | SLASH
            | PERCENT
            | PLUS_PERCENT
            | MINUS_PERCENT
            | STAR_PERCENT
            | EQ2
            | NEQ
            | LT
            | LTEQ
            | GT
            | GTEQ
            | AMP2
            | PIPE2
            | AMP
            | AMP_MUT
            | PIPE
            | CARET
            | SHL
            | QQ
            | PIPE_GT
            | CATCH_KW
            | DOT2
            | DOT2EQ
    ) || is_assign_op(k)
}

fn is_expr_start(k: SyntaxKind) -> bool {
    matches!(
        k,
        INT | FLOAT
            | STRING
            | RAW_STRING
            | TEMPLATE_START
            | CHAR
            | TRUE_KW
            | FALSE_KW
            | IDENT
            | SELF_KW
            | SELF_TYPE_KW
            | L_PAREN
            | L_BRACK
            | L_BRACE
            | IF_KW
            | MATCH_KW
            | FOR_KW
            | WHILE_KW
            | LOOP_KW
            | RETURN_KW
            | BREAK_KW
            | CONTINUE_KW
            | COMPTIME_KW
            | ERROR_KW
            | OK_KW
            | AT
            | BANG
            | MINUS
            | TILDE
            | AMP
            | AMP_MUT
            | TRY_KW
    )
}

fn is_type_start(k: SyntaxKind) -> bool {
    matches!(
        k,
        IDENT
            | SELF_TYPE_KW
            | AMP
            | AMP_MUT
            | L_BRACK
            | L_PAREN
            | FN_KW
            | PURE_KW
            | ESCAPING_KW
            | DYN_KW
            | BANG
    )
}

fn at_ident_text(p: &mut Parser, n: usize, text: &str) -> bool {
    p.nth(n) == IDENT && p.nth_text(n) == text
}

/// Run `f` with struct literals allowed (inside a delimiter) or not (in a head).
fn with_no_struct<T>(p: &mut Parser, no_struct: bool, f: impl FnOnce(&mut Parser) -> T) -> T {
    let saved = p.no_struct;
    p.no_struct = no_struct;
    let r = f(p);
    p.no_struct = saved;
    r
}

/// Run `f` inside a delimiter with the given newline sensitivity.
fn delimited<T>(p: &mut Parser, nl: bool, f: impl FnOnce(&mut Parser) -> T) -> T {
    p.push_nl(nl);
    let r = with_no_struct(p, false, f);
    p.pop_nl();
    r
}

/// `mut x` (E0009). Consumes `mut` into an ERROR node; `replace` is the fix text
/// for `prefix_start..` (`let mut ` becomes `var `).
fn mut_binding(p: &mut Parser, prefix_start: Option<usize>, replacement: &str) {
    let mut_span = p.cur_span();
    let after = p.nth_span(1).start;
    let start = prefix_start.unwrap_or(mut_span.start);
    let d = Diagnostic::error("E0009", "Mobius has no `mut` bindings", mut_span.clone())
        .with_note("mutable bindings use `var`")
        .with_fix(
            format!("write `{}`", replacement.trim()),
            Applicability::MachineApplicable,
            vec![Edit {
                span: start..after,
                replacement: replacement.to_string(),
            }],
        );
    p.push_diag(d);
    let m = p.start();
    p.bump(IDENT);
    m.complete(p, ERROR);
}

/// Nesting limit for expressions, types and patterns. Every recursive path
/// in the grammar passes through one of the guarded functions, so this bounds
/// stack use (and tree depth) on any input.
const MAX_DEPTH: u32 = 128;

fn guarded(
    p: &mut Parser,
    f: impl FnOnce(&mut Parser) -> Option<CompletedMarker>,
) -> Option<CompletedMarker> {
    if p.depth >= MAX_DEPTH {
        too_deep(p);
        return None;
    }
    p.depth += 1;
    let r = f(p);
    p.depth -= 1;
    r
}

/// Count one more level of left-nesting (`a.b().c`, `a + b + c`): these
/// build trees as deep as the chain is long. False, after E0013, when too deep.
fn nest(p: &mut Parser) -> bool {
    if p.depth >= MAX_DEPTH {
        too_deep(p);
        false
    } else {
        p.depth += 1;
        true
    }
}

/// E0013, then skip the over-deep construct: tokens up to an unmatched
/// closing delimiter or the end of the line, keeping delimiters balanced.
fn too_deep(p: &mut Parser) {
    if !p.too_deep_reported {
        p.too_deep_reported = true;
        let span = p.cur_span();
        p.push_diag(
            Diagnostic::error(
                "E0013",
                format!("nesting deeper than {MAX_DEPTH} levels"),
                span,
            )
            .with_note("split the expression with `let` bindings or helper functions"),
        );
    }
    let m = p.start();
    let mut depth = 0usize;
    let mut first = true;
    while !p.at_eof() {
        if depth == 0 && !first && p.raw_nl_before() {
            break;
        }
        match p.current() {
            L_BRACE | L_PAREN | L_BRACK | TEMPLATE_START => depth += 1,
            R_BRACE | R_PAREN | R_BRACK | TEMPLATE_END => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        p.bump_any();
        first = false;
    }
    m.complete(p, ERROR);
}

// ---------------------------------------------------------------- file & items

pub(crate) fn source_file(p: &mut Parser) {
    let m = p.start();
    while !p.at_eof() {
        let before = p.index();
        if is_item_start(p, true) || p.at(SEMICOLON) {
            stmt(p, true);
        } else {
            let found = p.found_token();
            let span = p.cur_span();
            let mut d =
                Diagnostic::error("E0001", format!("expected an item, found {found}"), span);
            if at_ident_text(p, 0, "use") {
                d = d.with_note("imports are written `import std.json`");
            } else if matches!(p.current(), LET_KW | VAR_KW) || is_expr_start(p.current()) {
                d = d.with_note("statements and expressions must be inside a function body");
            }
            if !p.at(ERROR_TOKEN) {
                p.push_diag(d);
            }
            skip_line(p);
        }
        if p.index() == before {
            p.err_and_bump("an item");
        }
    }
    m.complete(p, SOURCE_FILE);
}

fn distinct_ahead(p: &Parser, i: usize) -> bool {
    let keyword = p.tok_at(i);
    keyword.kind == IDENT
        && &p.src[keyword.start..keyword.end] == "distinct"
        && p.kind_at(i + 1) == IDENT
        && !p.tok_at(i + 1).nl_before
}

fn is_item_start(p: &mut Parser, top_level: bool) -> bool {
    match p.current() {
        FN_KW | STRUCT_KW | ENUM_KW | TRAIT_KW | IMPL_KW | CONST_KW | PUB_KW | IMPORT_KW => true,
        PURE_KW => p.nth(1) == FN_KW,
        DATA_KW => p.nth(1) == STRUCT_KW,
        ERROR_KW | TYPE_KW => p.nth(1) == IDENT,
        TEST_KW => matches!(p.nth(1), STRING | RAW_STRING),
        AT => attribute_ahead(p, top_level),
        IDENT => top_level && distinct_ahead(p, p.index()),
        _ => false,
    }
}

/// `@ident(...)` is an attribute only when an item follows (spec §2).
fn attribute_ahead(p: &mut Parser, top_level: bool) -> bool {
    let mut i = p.index();
    while p.kind_at(i) == AT {
        if p.kind_at(i + 1) != IDENT {
            return false;
        }
        i += 2;
        if p.kind_at(i) == L_PAREN {
            let mut depth = 0;
            loop {
                match p.kind_at(i) {
                    L_PAREN => depth += 1,
                    R_PAREN => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    EOF => return false,
                    _ => {}
                }
                i += 1;
            }
        }
    }
    let k = p.kind_at(i);
    (top_level && distinct_ahead(p, i))
        || matches!(
            k,
            FN_KW
                | STRUCT_KW
                | ENUM_KW
                | TRAIT_KW
                | IMPL_KW
                | CONST_KW
                | PUB_KW
                | TEST_KW
                | PURE_KW
                | DATA_KW
                | ERROR_KW
                | TYPE_KW
        )
}

fn item(p: &mut Parser, top_level: bool) {
    guarded(p, |p| {
        item_unguarded(p, top_level);
        None
    });
}

fn attributes(p: &mut Parser) {
    while p.at(AT) {
        let a = p.start();
        p.bump(AT);
        p.expect(IDENT);
        if p.at(L_PAREN) {
            arg_list(p);
        }
        a.complete(p, ATTRIBUTE);
    }
}

fn item_unguarded(p: &mut Parser, top_level: bool) {
    let m = p.start();
    attributes(p);
    if p.at(PUB_KW) {
        let v = p.start();
        p.bump(PUB_KW);
        if p.at(L_PAREN) && at_ident_text(p, 1, "pkg") && p.nth(2) == R_PAREN {
            p.bump(L_PAREN);
            p.bump(IDENT);
            p.bump(R_PAREN);
        }
        v.complete(p, VISIBILITY);
    }
    match p.current() {
        IMPORT_KW => {
            p.bump(IMPORT_KW);
            path(p);
            if p.eat(AS_KW) {
                p.expect(IDENT);
            }
            m.complete(p, IMPORT);
        }
        PURE_KW | FN_KW => fn_decl(p, m),
        DATA_KW | STRUCT_KW => {
            p.eat(DATA_KW);
            p.bump(STRUCT_KW);
            p.expect(IDENT);
            if p.at(LT) {
                generic_params(p);
            }
            if p.at(L_BRACE) {
                brace_list(p, FIELD_LIST, "a field", field);
            } else {
                p.error_expected("`{`");
            }
            m.complete(p, STRUCT_DECL);
        }
        ENUM_KW | ERROR_KW => {
            let kind = if p.at(ENUM_KW) { ENUM_DECL } else { ERROR_DECL };
            p.bump_any();
            p.expect(IDENT);
            if p.at(LT) {
                generic_params(p);
            }
            if p.at(L_BRACE) {
                brace_list(p, CASE_LIST, "a case", case);
            } else {
                p.error_expected("`{`");
            }
            m.complete(p, kind);
        }
        TRAIT_KW => {
            p.bump(TRAIT_KW);
            p.expect(IDENT);
            if p.at(LT) {
                generic_params(p);
            }
            item_list(p);
            m.complete(p, TRAIT_DECL);
        }
        IMPL_KW => {
            p.bump(IMPL_KW);
            if p.at(LT) {
                generic_params(p);
            }
            ty(p);
            if p.eat(FOR_KW) {
                ty(p);
            }
            item_list(p);
            m.complete(p, IMPL_DECL);
        }
        CONST_KW => {
            p.bump(CONST_KW);
            p.expect(IDENT);
            if p.eat(COLON) {
                ty_full(p);
            }
            if p.expect(EQ) {
                expr(p);
            }
            m.complete(p, CONST_DECL);
        }
        IDENT if top_level && distinct_ahead(p, p.index()) => {
            p.bump_n(DISTINCT_KW, 1);
            p.expect(IDENT);
            if p.expect(EQ) {
                ty_full(p);
            }
            m.complete(p, DISTINCT_DECL);
        }
        TYPE_KW => {
            p.bump(TYPE_KW);
            p.expect(IDENT);
            if p.at(LT) {
                generic_params(p);
            }
            if p.expect(EQ) {
                ty_full(p);
                if p.at(IN_KW) && !p.at_nl() {
                    p.bump(IN_KW);
                    expr(p);
                }
            }
            m.complete(p, TYPE_ALIAS);
        }
        TEST_KW => {
            p.bump(TEST_KW);
            if !p.eat(STRING) && !p.eat(RAW_STRING) {
                p.error_expected("a test name string");
            }
            if p.at(FOR_KW) {
                p.bump(FOR_KW);
                if p.at(L_PAREN) {
                    param_list(p);
                } else {
                    p.error_expected("`(`");
                }
            }
            if at_ident_text(p, 0, "deterministic") {
                p.bump(IDENT);
            }
            if p.at(L_BRACE) {
                block(p);
            } else {
                p.error_expected("`{`");
            }
            m.complete(p, TEST_DECL);
        }
        _ => {
            p.error_expected("an item after attributes or `pub`");
            m.complete(p, ERROR);
        }
    }
}

fn item_list(p: &mut Parser) {
    if !p.at(L_BRACE) {
        p.error_expected("`{`");
        return;
    }
    let m = p.start();
    let open = p.cur_span();
    p.bump(L_BRACE);
    delimited(p, true, |p| {
        while !p.at(R_BRACE) && !p.at_eof() {
            let before = p.index();
            if is_item_start(p, false) || p.at(SEMICOLON) {
                stmt(p, false);
            } else {
                p.error_expected("an item");
                skip_line(p);
            }
            if p.index() == before {
                p.err_and_bump("an item");
            }
        }
    });
    p.expect_closing(R_BRACE, open);
    m.complete(p, ITEM_LIST);
}

fn fn_decl(p: &mut Parser, m: crate::parser::Marker) {
    p.eat(PURE_KW);
    p.expect(FN_KW);
    p.expect(IDENT);
    if p.at(LT) {
        generic_params(p);
    }
    if p.at(L_PAREN) {
        param_list(p);
    } else {
        p.error_expected("`(`");
    }
    thin_arrow(p);
    if is_type_start(p.current()) && !p.at_nl() {
        let r = p.start();
        ty_full(p);
        r.complete(p, RET_TYPE);
    }
    if p.at(EFFECTS_KW) {
        let e = p.start();
        p.bump(EFFECTS_KW);
        if p.at(L_PAREN) {
            let open = p.cur_span();
            p.bump(L_PAREN);
            delimited(p, false, |p| {
                while p.expect(IDENT) {
                    if !p.eat(COMMA) {
                        break;
                    }
                }
            });
            p.expect_closing(R_PAREN, open);
        } else {
            p.error_expected("`(`");
        }
        e.complete(p, EFFECTS);
    }
    while matches!(p.current(), REQUIRES_KW | ENSURES_KW) {
        let c = p.start();
        p.bump_any();
        with_no_struct(p, true, expr);
        c.complete(p, CONTRACT);
    }
    if p.at(L_BRACE) {
        block(p);
    } else if p.at(EQ) {
        let b = p.start();
        p.bump(EQ);
        expr(p);
        b.complete(p, FN_BODY);
    } else if !(p.at_nl() || p.at(R_BRACE) || p.at_eof() || p.at(SEMICOLON)) {
        p.error_expected("a return type, `{` or `=`");
    }
    m.complete(p, FN_DECL);
}

/// `->` before a return type (E0007).
fn thin_arrow(p: &mut Parser) {
    if p.at(THIN_ARROW) {
        let span = p.cur_span();
        let after = p.nth_span(1).start;
        p.push_diag(
            Diagnostic::error("E0007", "Mobius has no `->` before a return type", span)
                .with_note("the return type follows the parameters: `fn add(a: i64, b: i64) i64`")
                .with_fix(
                    "remove `->`",
                    Applicability::MachineApplicable,
                    vec![Edit {
                        span: p.cur_span().start..after,
                        replacement: String::new(),
                    }],
                ),
        );
        let m = p.start();
        p.bump(THIN_ARROW);
        m.complete(p, ERROR);
    }
}

fn param_list(p: &mut Parser) {
    let m = p.start();
    let open = p.cur_span();
    p.bump(L_PAREN);
    delimited(p, false, |p| {
        while !p.at(R_PAREN) && !p.at_eof() {
            let before = p.index();
            param(p);
            if p.index() == before {
                p.err_and_bump("a parameter");
            }
            if !p.eat(COMMA) {
                break;
            }
        }
    });
    p.expect_closing(R_PAREN, open);
    m.complete(p, PARAM_LIST);
}

fn param(p: &mut Parser) {
    let m = p.start();
    if at_ident_text(p, 0, "mut") && p.nth(1) == SELF_KW {
        let span = p.cur_span();
        let end = p.nth_span(1).end;
        p.push_diag(
            Diagnostic::error("E0009", "Mobius has no `mut self`", span).with_fix(
                "take an exclusive borrow",
                Applicability::MachineApplicable,
                vec![Edit {
                    span: p.cur_span().start..end,
                    replacement: "self: &mut Self".into(),
                }],
            ),
        );
        let e = p.start();
        p.bump(IDENT);
        e.complete(p, ERROR);
    }
    if p.at(SELF_KW) || (p.at(VAR_KW) && p.nth(1) == SELF_KW) {
        p.eat(VAR_KW);
        p.bump(SELF_KW);
        if p.eat(COLON) {
            ty_full(p);
        }
        m.complete(p, SELF_PARAM);
        return;
    }
    if at_ident_text(p, 0, "mut") && p.nth(1) == IDENT {
        mut_binding(p, None, "var ");
    }
    p.eat(COMPTIME_KW);
    p.eat(VAR_KW);
    pattern(p);
    if p.expect(COLON) {
        ty_full(p);
    }
    if p.eat(EQ) {
        expr(p);
    }
    m.complete(p, PARAM);
}

/// A `{ ... }` list whose elements are separated by `,` or newlines.
fn brace_list(p: &mut Parser, kind: SyntaxKind, what: &str, elem: fn(&mut Parser)) {
    let m = p.start();
    let open = p.cur_span();
    p.bump(L_BRACE);
    delimited(p, true, |p| {
        while !p.at(R_BRACE) && !p.at_eof() {
            let before = p.index();
            elem(p);
            if p.index() == before {
                p.err_and_bump(what);
                continue;
            }
            if p.eat(COMMA) || p.at(R_BRACE) || p.at_nl() {
                continue;
            }
            if p.at(SEMICOLON) {
                semicolon(p, ",");
                continue;
            }
            p.error_expected("`,` or a newline");
            skip_line(p);
        }
    });
    p.expect_closing(R_BRACE, open);
    m.complete(p, kind);
}

fn field(p: &mut Parser) {
    let before = p.index();
    let m = p.start();
    // Field attributes such as `@json("type")` (spec §4.5).
    attributes(p);
    if p.at(PUB_KW) {
        let v = p.start();
        p.bump(PUB_KW);
        if p.at(L_PAREN) && at_ident_text(p, 1, "pkg") && p.nth(2) == R_PAREN {
            p.bump(L_PAREN);
            p.bump(IDENT);
            p.bump(R_PAREN);
        }
        v.complete(p, VISIBILITY);
    }
    if !p.at(IDENT) {
        if p.index() == before {
            m.abandon(p);
        } else {
            p.error_expected("a field name");
            m.complete(p, FIELD);
        }
        return;
    }
    p.bump(IDENT);
    if p.expect(COLON) {
        ty_full(p);
    }
    if p.eat(EQ) {
        expr(p);
    }
    m.complete(p, FIELD);
}

fn case(p: &mut Parser) {
    if !p.at(IDENT) {
        return;
    }
    let m = p.start();
    p.bump(IDENT);
    if p.at(L_PAREN) {
        let f = p.start();
        let open = p.cur_span();
        p.bump(L_PAREN);
        delimited(p, false, |p| {
            while p.at(IDENT) {
                let fm = p.start();
                p.bump(IDENT);
                if p.expect(COLON) {
                    ty_full(p);
                }
                fm.complete(p, FIELD);
                if !p.eat(COMMA) {
                    break;
                }
            }
        });
        p.expect_closing(R_PAREN, open);
        f.complete(p, FIELD_LIST);
    }
    m.complete(p, CASE);
}

fn generic_params(p: &mut Parser) {
    let m = p.start();
    p.bump(LT);
    delimited(p, false, |p| {
        loop {
            let g = p.start();
            if p.eat(COMPTIME_KW) {
                p.expect(IDENT);
                if p.expect(COLON) {
                    ty(p);
                }
            } else if p.eat(IDENT) {
                if p.eat(COLON) {
                    let b = p.start();
                    path_type(p);
                    while p.eat(PLUS) {
                        path_type(p);
                    }
                    b.complete(p, BOUND);
                }
            } else {
                p.error_expected("a generic parameter");
                g.abandon(p);
                break;
            }
            g.complete(p, GENERIC_PARAM);
            if !p.eat(COMMA) || p.at(GT) {
                break;
            }
        }
    });
    p.expect(GT);
    m.complete(p, GENERIC_PARAMS);
}

fn path(p: &mut Parser) {
    let m = p.start();
    if !p.eat(IDENT) {
        p.error_expected("a name");
    }
    loop {
        if p.at(DOT) && p.nth(1) == IDENT {
            p.bump(DOT);
            p.bump(IDENT);
        } else if p.at(COLON2) && p.nth(1) == IDENT {
            colon2(p);
            p.bump(IDENT);
        } else {
            break;
        }
    }
    m.complete(p, PATH);
}

/// `::` (E0008): reported, kept in the tree, treated as `.`.
fn colon2(p: &mut Parser) {
    let span = p.cur_span();
    p.push_diag(
        Diagnostic::error("E0008", "paths use `.`, not `::`", span.clone()).with_fix(
            "replace `::` with `.`",
            Applicability::MachineApplicable,
            vec![Edit {
                span,
                replacement: ".".into(),
            }],
        ),
    );
    p.bump(COLON2);
}

/// `;` (E0006): reported with a fix and consumed into an ERROR node.
fn semicolon(p: &mut Parser, replacement: &str) {
    let span = p.cur_span();
    let more_on_line = !p.nth_span(1).is_empty() && {
        let next = p.nth(1);
        let nl = p.tok_at(p.index() + 1).nl_before;
        !nl && next != R_BRACE && next != EOF
    };
    let (msg, rep) = if more_on_line && replacement.is_empty() {
        ("put the next statement on its own line", "\n".to_string())
    } else if replacement.is_empty() {
        ("remove the semicolon", String::new())
    } else {
        ("replace `;` with `,`", replacement.to_string())
    };
    let edit_span = if rep == "\n" {
        span.start..p.nth_span(1).start
    } else {
        span.clone()
    };
    p.push_diag(
        Diagnostic::error("E0006", "Mobius has no semicolons", span)
            .with_note("a newline ends a statement")
            .with_fix(
                msg,
                Applicability::MachineApplicable,
                vec![Edit {
                    span: edit_span,
                    replacement: rep,
                }],
            ),
    );
    let m = p.start();
    p.bump(SEMICOLON);
    m.complete(p, ERROR);
}

/// Skip to the end of the line (or a closing `}`), keeping braces balanced.
fn skip_line(p: &mut Parser) {
    let m = p.start();
    let mut depth = 0usize;
    let mut first = true;
    while !p.at_eof() {
        if depth == 0 && !first && (p.raw_nl_before() || p.at(R_BRACE)) {
            break;
        }
        if depth == 0 && first && p.at(R_BRACE) {
            break;
        }
        match p.current() {
            L_BRACE | L_PAREN | L_BRACK => depth += 1,
            R_BRACE | R_PAREN | R_BRACK => depth = depth.saturating_sub(1),
            _ => {}
        }
        p.bump_any();
        first = false;
    }
    m.complete(p, ERROR);
}

// ---------------------------------------------------------------- statements

pub(crate) fn block(p: &mut Parser) -> Option<CompletedMarker> {
    guarded(p, |p| Some(block_unguarded(p)))
}

fn block_unguarded(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    let open = p.cur_span();
    p.bump(L_BRACE);
    delimited(p, true, |p| {
        while !p.at(R_BRACE) && !p.at_eof() {
            let before = p.index();
            stmt(p, false);
            if p.index() == before {
                p.err_and_bump("a statement");
            }
        }
    });
    p.expect_closing(R_BRACE, open);
    m.complete(p, BLOCK)
}

fn stmt(p: &mut Parser, top_level: bool) {
    match p.current() {
        SEMICOLON => {
            semicolon(p, "");
            return;
        }
        LET_KW | VAR_KW => let_stmt(p),
        DEFER_KW | ERRDEFER_KW => defer_stmt(p),
        _ if is_item_start(p, top_level) => item(p, top_level),
        k if is_leading_binop(k) => leading_binop(p),
        _ => {
            let m = p.start();
            if expr_inner(p).is_none() {
                m.abandon(p);
                return stmt_end(p);
            }
            if is_assign_op(p.current()) && !p.at_nl() {
                p.bump_any();
                expr(p);
                m.complete(p, ASSIGN_STMT);
            } else {
                m.complete(p, EXPR_STMT);
            }
        }
    }
    stmt_end(p);
}

/// A statement that starts with a binary operator (E0003).
fn leading_binop(p: &mut Parser) {
    let op = p.cur_span();
    let k = p.current();
    let after_stmt = p.raw_nl_before() && !matches!(p.prev_kind(), None | Some(L_BRACE));
    let text = p.nth_text(0).to_string();
    if after_stmt {
        let fix = p.leading_operator_fix(op.clone());
        p.push_diag(
            Diagnostic::error(
                "E0003",
                format!("line starts with the binary operator `{text}`"),
                op,
            )
            .with_note("a newline ends the statement before it; put the operator at the end of the previous line to continue it")
            .with_fix("move the operator to the end of the previous line", Applicability::MachineApplicable, fix),
        );
    } else if matches!(k, MINUS | AMP | AMP_MUT) {
        p.push_diag(
            Diagnostic::error("E0003", format!("statement starts with `{text}`"), op)
                .with_note("a statement that starts with prefix `-`, `&` or `&mut` is written in parentheses: `(-x).max(x)`"),
        );
        let m = p.start();
        expr_inner(p);
        m.complete(p, EXPR_STMT);
        return;
    } else {
        p.error_expected("a statement");
    }
    let m = p.start();
    p.bump_any();
    if is_expr_start(p.current()) {
        expr(p);
    }
    m.complete(p, ERROR);
}

fn stmt_end(p: &mut Parser) {
    if p.at(SEMICOLON) {
        semicolon(p, "");
        return;
    }
    if p.at_nl() || p.at(R_BRACE) || p.at_eof() || p.eat(COMMA) {
        return;
    }
    p.error_expected("a newline or `}` after the statement");
    skip_line(p);
}

fn let_stmt(p: &mut Parser) {
    let m = p.start();
    let kind = if p.at(LET_KW) { LET_STMT } else { VAR_STMT };
    let kw = p.cur_span();
    p.bump_any();
    if at_ident_text(p, 0, "mut") && matches!(p.nth(1), IDENT | L_PAREN | L_BRACE | L_BRACK) {
        if kind == LET_STMT {
            mut_binding(p, Some(kw.start), "var ");
        } else {
            mut_binding(p, None, "");
        }
    }
    pattern(p);
    if p.eat(COLON) {
        ty_full(p);
    }
    if p.expect(EQ) {
        expr(p);
    }
    m.complete(p, kind);
}

fn defer_stmt(p: &mut Parser) {
    let m = p.start();
    if p.eat(ERRDEFER_KW) {
        if p.eat(PIPE) {
            p.expect(IDENT);
            p.expect(PIPE);
        }
    } else {
        p.bump(DEFER_KW);
    }
    if p.at(L_BRACE) {
        block(p);
    } else {
        let s = p.start();
        expr_inner(p);
        if is_assign_op(p.current()) && !p.at_nl() {
            p.bump_any();
            expr(p);
            s.complete(p, ASSIGN_STMT);
        } else {
            s.complete(p, EXPR_STMT);
        }
    }
    m.complete(p, DEFER_STMT);
}

// ---------------------------------------------------------------- expressions

/// An expression where assignment is not allowed (E0004 otherwise).
pub(crate) fn expr(p: &mut Parser) -> Option<CompletedMarker> {
    let cm = expr_inner(p)?;
    if is_assign_op(p.current()) && !p.at_nl() {
        let span = p.cur_span();
        p.push_diag(
            Diagnostic::error(
                "E0004",
                "assignment is a statement, not an expression",
                span,
            )
            .with_note("use a block where a value is expected: `=> { n += by }`"),
        );
        // One diagnostic per chain; parse `a = b = c` iteratively.
        let m = cm.precede(p);
        while is_assign_op(p.current()) && !p.at_nl() {
            p.bump_any();
            if expr_inner(p).is_none() {
                break;
            }
        }
        return Some(m.complete(p, ERROR));
    }
    Some(cm)
}

fn expr_inner(p: &mut Parser) -> Option<CompletedMarker> {
    if lambda_ahead(p) {
        return guarded(p, |p| Some(lambda(p)));
    }
    expr_no_lambda(p)
}

fn lambda_ahead(p: &mut Parser) -> bool {
    match p.current() {
        IDENT => p.nth(1) == FAT_ARROW,
        L_PAREN => {
            let mut i = p.index();
            let mut depth = 0i32;
            loop {
                match p.kind_at(i) {
                    L_PAREN | L_BRACK | L_BRACE => depth += 1,
                    R_PAREN | R_BRACK | R_BRACE => {
                        depth -= 1;
                        if depth <= 0 {
                            return p.kind_at(i + 1) == FAT_ARROW;
                        }
                    }
                    EOF => return false,
                    _ => {}
                }
                i += 1;
            }
        }
        _ => false,
    }
}

fn lambda(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    if p.at(IDENT) {
        let lp = p.start();
        let ip = p.start();
        p.bump(IDENT);
        ip.complete(p, IDENT_PAT);
        lp.complete(p, LAMBDA_PARAM);
    } else {
        let pl = p.start();
        let open = p.cur_span();
        p.bump(L_PAREN);
        delimited(p, false, |p| {
            while !p.at(R_PAREN) && !p.at_eof() {
                let lp = p.start();
                pattern(p);
                if p.eat(COLON) {
                    ty_full(p);
                }
                lp.complete(p, LAMBDA_PARAM);
                if !p.eat(COMMA) {
                    break;
                }
            }
        });
        p.expect_closing(R_PAREN, open);
        pl.complete(p, PARAM_LIST);
    }
    p.expect(FAT_ARROW);
    let body_start = p.cur_span().start;
    if let Some(body) = expr_inner(p) {
        if is_assign_op(p.current()) && !p.at_nl() {
            let span = p.cur_span();
            let a = body.precede(p);
            p.bump_any();
            expr(p);
            let end = p.prev_end();
            a.complete(p, ASSIGN_STMT);
            p.push_diag(
                Diagnostic::error(
                    "E0004",
                    "assignment is a statement, not an expression",
                    span,
                )
                .with_note("a lambda body that assigns must be a block")
                .with_fix(
                    "wrap the assignment in a block",
                    Applicability::MachineApplicable,
                    vec![
                        Edit {
                            span: body_start..body_start,
                            replacement: "{ ".into(),
                        },
                        Edit {
                            span: end..end,
                            replacement: " }".into(),
                        },
                    ],
                ),
            );
        }
    }
    m.complete(p, LAMBDA)
}

/// `binary { catch_tail }` (spec §2, §8.4).
fn expr_no_lambda(p: &mut Parser) -> Option<CompletedMarker> {
    let mut lhs = expr_bp(p, 1)?;
    let base = p.depth;
    while p.at(CATCH_KW) && !p.at_nl() {
        if !nest(p) {
            break;
        }
        let m = lhs.precede(p);
        p.bump(CATCH_KW);
        if matches!(p.current(), IDENT | UNDERSCORE) && p.nth(1) == FAT_ARROW {
            let h = p.start();
            let name = p.current();
            p.bump(name);
            p.bump(FAT_ARROW);
            expr_bp(p, 1);
            h.complete(p, CATCH_HANDLER);
        } else {
            expr_bp(p, 1);
        }
        lhs = m.complete(p, CATCH_EXPR);
    }
    p.depth = base;
    Some(lhs)
}

/// `(token kind, raw tokens, left bp, right bp, non-associative)`.
fn binop(p: &mut Parser) -> Option<(SyntaxKind, u8, u8, u8, bool)> {
    let k = p.current();
    let (kind, n) = if k == GT && p.nth(1) == GT && p.nth_adjacent(1) {
        (SHR, 2)
    } else {
        (k, 1)
    };
    let (l, nonassoc, right) = match kind {
        PIPE_GT => (2, false, false),
        QQ => (4, false, true),
        PIPE2 => (6, false, false),
        AMP2 => (8, false, false),
        EQ2 | NEQ | LT | LTEQ | GT | GTEQ => (10, true, false),
        DOT2 | DOT2EQ => (12, true, false),
        PIPE => (14, false, false),
        CARET => (16, false, false),
        AMP => (18, false, false),
        SHL | SHR => (20, false, false),
        PLUS | MINUS | PLUS_PERCENT | MINUS_PERCENT => (22, false, false),
        STAR | SLASH | PERCENT | STAR_PERCENT => (24, false, false),
        _ => return None,
    };
    let r = if right { l } else { l + 1 };
    Some((kind, n, l, r, nonassoc))
}

fn expr_bp(p: &mut Parser, min: u8) -> Option<CompletedMarker> {
    let mut lhs = cast_expr(p)?;
    let base = p.depth;
    let mut last_nonassoc: Option<(u8, String)> = None;
    loop {
        if p.at_nl() {
            break;
        }
        let Some((kind, n, l, r, nonassoc)) = binop(p) else {
            break;
        };
        if l < min || !nest(p) {
            break;
        }
        let op_span = p.cur_span().start..p.nth_span(n as usize - 1).end;
        let op_text = p.src[op_span.clone()].to_string();
        if kind == QQ {
            p.push_diag(
                Diagnostic::error("E0014", "Mobius has no `??` operator", op_span.clone())
                    .with_note("a value that may be missing is an `Option<T>` (`Some(value)` or `None`), handled with `match` (spec §9)"),
            );
        }
        if nonassoc {
            if let Some((level, prev)) = &last_nonassoc {
                if *level == l {
                    let what = if l == 10 { "comparison" } else { "range" };
                    p.push_diag(
                        Diagnostic::error(
                            "E0002",
                            format!("{what} operators cannot be chained: `{prev}` then `{op_text}`"),
                            op_span.clone(),
                        )
                        .with_note(if l == 10 {
                            "write `a < b && b < c`; a generic call needs `>(` with no space (spec §2.2)"
                        } else {
                            "parenthesize one of the ranges"
                        }),
                    );
                }
            }
        }
        let m = lhs.precede(p);
        p.bump_n(kind, n);
        let is_range = matches!(kind, DOT2 | DOT2EQ);
        let rhs = if is_range && matches!(p.current(), R_BRACK) {
            None
        } else {
            expr_bp(p, r)
        };
        if kind == PIPE_GT {
            if let Some(rhs) = rhs {
                if rhs.kind != CALL_EXPR {
                    let end = p.prev_end();
                    let d = Diagnostic::error(
                        "E0005",
                        "the right side of `|>` must be a call",
                        op_span.start..end,
                    )
                    .with_note("`x |> f(a)` is `f(x, a)`");
                    // Only a bare callee can be fixed by appending `()`; for
                    // `x |> f() ?? y` the right side is `f() ?? y`.
                    let d = if matches!(rhs.kind, PATH_EXPR | FIELD_EXPR) {
                        d.with_fix(
                            "call it",
                            Applicability::MachineApplicable,
                            vec![Edit {
                                span: end..end,
                                replacement: "()".into(),
                            }],
                        )
                    } else {
                        d.with_note(
                            "`|>` binds looser than every other binary operator: parenthesize the pipe, as in `(x |> f()) || y`",
                        )
                    };
                    p.push_diag(d);
                }
            }
        }
        lhs = m.complete(p, if is_range { RANGE_EXPR } else { BIN_EXPR });
        last_nonassoc = nonassoc.then_some((l, op_text));
    }
    p.depth = base;
    Some(lhs)
}

fn cast_expr(p: &mut Parser) -> Option<CompletedMarker> {
    let mut lhs = prefix_expr(p)?;
    let base = p.depth;
    while p.at(AS_KW) && !p.at_nl() {
        if !nest(p) {
            break;
        }
        let m = lhs.precede(p);
        p.bump(AS_KW);
        ty(p);
        lhs = m.complete(p, CAST_EXPR);
    }
    p.depth = base;
    Some(lhs)
}

fn prefix_expr(p: &mut Parser) -> Option<CompletedMarker> {
    guarded(p, prefix_expr_unguarded)
}

fn prefix_expr_unguarded(p: &mut Parser) -> Option<CompletedMarker> {
    match p.current() {
        BANG | MINUS | TILDE | AMP | AMP_MUT | TRY_KW => {
            let m = p.start();
            p.bump_any();
            prefix_expr(p);
            Some(m.complete(p, PREFIX_EXPR))
        }
        _ => postfix_expr(p),
    }
}

/// Whether `<` at the current token starts generic arguments (spec §2.2).
fn generic_args_ahead(p: &mut Parser) -> bool {
    let start = p.index();
    let mut i = start;
    let mut depth = 0i32;
    let mut parens = 0i32;
    loop {
        if i - start > 256 {
            return false;
        }
        match p.kind_at(i) {
            LT => depth += 1,
            GT => {
                depth -= 1;
                if depth == 0 {
                    if parens != 0 {
                        return false;
                    }
                    let next = p.tok_at(i + 1);
                    let glued = next.start == p.tok_at(i).end;
                    return next.nl_before
                        || match next.kind {
                            L_PAREN => glued,
                            DOT | L_BRACE | R_PAREN | COMMA | R_BRACK | R_BRACE | EQ | EOF => true,
                            _ => false,
                        };
                }
            }
            L_PAREN | L_BRACK => parens += 1,
            R_PAREN | R_BRACK => {
                if parens == 0 {
                    return false;
                }
                parens -= 1;
            }
            IDENT | DOT | COMMA | AMP | AMP_MUT | QUESTION | BANG | PIPE | INT | FN_KW | DYN_KW
            | PURE_KW | ESCAPING_KW | SELF_TYPE_KW | PLUS => {}
            _ => return false,
        }
        i += 1;
    }
}

fn generic_args(p: &mut Parser) {
    let m = p.start();
    p.bump(LT);
    delimited(p, false, |p| {
        loop {
            if ty_full(p).is_none() {
                break;
            }
            if !p.eat(COMMA) || p.at(GT) {
                break;
            }
        }
    });
    p.expect(GT);
    m.complete(p, GENERIC_ARGS);
}

fn postfix_expr(p: &mut Parser) -> Option<CompletedMarker> {
    let chain_start = p.cur_span().start;
    let (mut lhs, mut path_like) = primary(p)?;
    let base = p.depth;
    loop {
        if !postfix_continues(p) || !nest(p) {
            break;
        }
        match p.current() {
            DOT | QDOT | COLON2 => {
                if p.at(COLON2) && p.at_nl() {
                    break;
                }
                if p.at(QDOT) {
                    p.push_diag(
                        Diagnostic::error("E0014", "Mobius has no `?.` operator", p.cur_span())
                            .with_note("a value that may be missing is an `Option<T>` (`Some(value)` or `None`), handled with `match` (spec §9)"),
                    );
                }
                let kind = FIELD_EXPR;
                let m = lhs.precede(p);
                if p.at(COLON2) {
                    colon2(p);
                } else {
                    p.bump_any();
                }
                if p.at(IDENT) {
                    p.bump(IDENT);
                    if p.at(LT) && !p.at_nl() && generic_args_ahead(p) {
                        generic_args(p);
                    }
                } else if kind == FIELD_EXPR && p.at(INT) {
                    p.bump(INT);
                    path_like = false;
                } else {
                    p.error_expected("a field or method name");
                }
                lhs = m.complete(p, kind);
            }
            L_PAREN if !p.at_nl() => {
                let m = lhs.precede(p);
                arg_list(p);
                lhs = m.complete(p, CALL_EXPR);
                path_like = false;
            }
            L_BRACK if !p.at_nl() => {
                let m = lhs.precede(p);
                let open = p.cur_span();
                p.bump(L_BRACK);
                delimited(p, false, |p| {
                    if matches!(p.current(), DOT2 | DOT2EQ) {
                        let r = p.start();
                        p.bump_any();
                        if !p.at(R_BRACK) {
                            expr_bp(p, 13);
                        }
                        r.complete(p, RANGE_EXPR);
                    } else {
                        expr(p);
                    }
                });
                p.expect_closing(R_BRACK, open);
                lhs = m.complete(p, INDEX_EXPR);
                path_like = false;
            }
            BANG if !p.at_nl() => {
                let m = lhs.precede(p);
                p.bump(BANG);
                lhs = m.complete(p, UNWRAP_EXPR);
                path_like = false;
            }
            QUESTION if !p.at_nl() => {
                let span = p.cur_span();
                let start = chain_start;
                p.push_diag(
                    Diagnostic::error("E0010", "Mobius has no postfix `?` operator", span.clone())
                        .with_note("propagate errors with the prefix `try`")
                        .with_fix(
                            "use `try`",
                            Applicability::MaybeIncorrect,
                            vec![
                                Edit {
                                    span: start..start,
                                    replacement: "try ".into(),
                                },
                                Edit {
                                    span,
                                    replacement: String::new(),
                                },
                            ],
                        ),
                );
                let m = lhs.precede(p);
                p.bump(QUESTION);
                lhs = m.complete(p, ERROR);
                path_like = false;
            }
            L_BRACE if path_like && !p.no_struct && !p.at_nl() => {
                let m = lhs.precede(p);
                struct_lit_body(p);
                lhs = m.complete(p, STRUCT_LIT);
                path_like = false;
            }
            _ => break,
        }
    }
    p.depth = base;
    Some(lhs)
}

/// Whether the token after a postfix operand extends the chain.
fn postfix_continues(p: &mut Parser) -> bool {
    match p.current() {
        DOT | QDOT => true,
        COLON2 => !p.at_nl(),
        L_PAREN | L_BRACK | BANG | QUESTION => !p.at_nl(),
        L_BRACE => !p.at_nl() && !p.no_struct,
        _ => false,
    }
}

fn struct_lit_body(p: &mut Parser) {
    let open = p.cur_span();
    p.bump(L_BRACE);
    delimited(p, true, |p| {
        while !p.at(R_BRACE) && !p.at_eof() {
            let f = p.start();
            if p.at(DOT3) {
                p.bump(DOT3);
                expr(p);
                f.complete(p, SPREAD);
            } else if p.at(IDENT) {
                p.bump(IDENT);
                if p.eat(COLON) {
                    expr(p);
                }
                f.complete(p, FIELD_INIT);
            } else {
                f.abandon(p);
                p.err_and_bump("a field initializer");
                continue;
            }
            if p.eat(COMMA) || p.at(R_BRACE) || p.at_nl() {
                continue;
            }
            p.error_expected("`,` or `}`");
            skip_line(p);
        }
    });
    p.expect_closing(R_BRACE, open);
}

fn arg_list(p: &mut Parser) {
    let m = p.start();
    let open = p.cur_span();
    p.bump(L_PAREN);
    delimited(p, false, |p| {
        while !p.at(R_PAREN) && !p.at_eof() {
            let a = p.start();
            if p.at(DOT3) {
                p.bump(DOT3);
                expr(p);
                a.complete(p, SPREAD);
            } else {
                if p.at(IDENT) && p.nth(1) == COLON {
                    p.bump(IDENT);
                    p.bump(COLON);
                }
                if expr(p).is_none() {
                    a.abandon(p);
                    if !matches!(p.current(), COMMA | R_PAREN) {
                        p.err_and_bump("an argument");
                    }
                } else {
                    a.complete(p, ARG);
                }
            }
            if !p.eat(COMMA) {
                break;
            }
        }
    });
    p.expect_closing(R_PAREN, open);
    m.complete(p, ARG_LIST);
}

fn primary(p: &mut Parser) -> Option<(CompletedMarker, bool)> {
    let m = p.start();
    let kind = match p.current() {
        INT | FLOAT | STRING | RAW_STRING | CHAR | TRUE_KW | FALSE_KW => {
            p.bump_any();
            LITERAL
        }
        TEMPLATE_START => {
            template(p);
            TEMPLATE
        }
        IDENT | SELF_TYPE_KW => {
            p.bump_any();
            if p.at(LT) && !p.at_nl() && generic_args_ahead(p) {
                generic_args(p);
            }
            return Some((m.complete(p, PATH_EXPR), true));
        }
        SELF_KW => {
            p.bump(SELF_KW);
            PATH_EXPR
        }
        L_PAREN => {
            let open = p.cur_span();
            p.bump(L_PAREN);
            let kind = delimited(p, false, |p| {
                if p.at(R_PAREN) {
                    return TUPLE_EXPR;
                }
                expr(p);
                if !p.at(COMMA) {
                    return PAREN_EXPR;
                }
                while p.eat(COMMA) {
                    if p.at(R_PAREN) {
                        break;
                    }
                    expr(p);
                }
                TUPLE_EXPR
            });
            p.expect_closing(R_PAREN, open);
            kind
        }
        L_BRACK => {
            let open = p.cur_span();
            p.bump(L_BRACK);
            delimited(p, false, |p| {
                while !p.at(R_BRACK) && !p.at_eof() {
                    if p.at(DOT3) {
                        let s = p.start();
                        p.bump(DOT3);
                        expr(p);
                        s.complete(p, SPREAD);
                    } else if expr(p).is_none() {
                        break;
                    }
                    if !p.eat(COMMA) {
                        break;
                    }
                }
            });
            p.expect_closing(R_BRACK, open);
            LIST_EXPR
        }
        L_BRACE => {
            m.abandon(p);
            return block(p).map(|b| (b, false));
        }
        IF_KW => {
            m.abandon(p);
            return Some((if_expr(p), false));
        }
        MATCH_KW => {
            match_body(p);
            MATCH_EXPR
        }
        FOR_KW => {
            p.bump(FOR_KW);
            with_no_struct(p, true, |p| {
                pattern(p);
                if p.expect(IN_KW) {
                    head(p);
                }
            });
            body_block(p);
            FOR_EXPR
        }
        WHILE_KW => {
            p.bump(WHILE_KW);
            cond(p);
            body_block(p);
            WHILE_EXPR
        }
        LOOP_KW => {
            p.bump(LOOP_KW);
            body_block(p);
            LOOP_EXPR
        }
        RETURN_KW | BREAK_KW => {
            let kind = if p.at(RETURN_KW) {
                RETURN_EXPR
            } else {
                BREAK_EXPR
            };
            p.bump_any();
            if !p.at_nl() && is_expr_start(p.current()) {
                expr(p);
            }
            kind
        }
        CONTINUE_KW => {
            p.bump(CONTINUE_KW);
            CONTINUE_EXPR
        }
        COMPTIME_KW => {
            p.bump(COMPTIME_KW);
            if p.at(L_BRACE) {
                block(p);
            } else {
                expr(p);
            }
            COMPTIME_EXPR
        }
        ERROR_KW => {
            p.bump(ERROR_KW);
            if p.expect(DOT) {
                p.expect(IDENT);
                if p.at(L_PAREN) && !p.at_nl() {
                    arg_list(p);
                }
            }
            ERROR_EXPR
        }
        OK_KW => {
            p.bump(OK_KW);
            if p.at(L_PAREN) {
                arg_list(p);
            } else {
                p.error_expected("`(`");
            }
            OK_EXPR
        }
        AT => {
            p.bump(AT);
            p.expect(IDENT);
            if p.at(LT) && generic_args_ahead(p) {
                generic_args(p);
            }
            if p.at(L_PAREN) {
                arg_list(p);
            } else {
                p.error_expected("`(`");
            }
            BUILTIN_EXPR
        }
        UNDERSCORE => {
            let span = p.cur_span();
            p.push_diag(Diagnostic::error(
                "E0001",
                "`_` is a wildcard pattern and cannot be used as a value",
                span,
            ));
            p.bump(UNDERSCORE);
            ERROR
        }
        PIPE | PIPE2 => {
            // `|x| body` and `|| body` are not lambda syntax (§3).
            m.abandon(p);
            let found = p.found();
            p.push_diag(
                Diagnostic::error(
                    "E0001",
                    format!("expected an expression, found {found}"),
                    p.cur_span(),
                )
                .with_note("lambdas are written `x => body`, `(a, b) => body` or `() => body`"),
            );
            return None;
        }
        _ => {
            m.abandon(p);
            p.error_expected("an expression");
            return None;
        }
    };
    Some((m.complete(p, kind), false))
}

fn body_block(p: &mut Parser) {
    if p.at(L_BRACE) {
        block(p);
    } else {
        p.error_expected("`{`");
    }
}

fn cond(p: &mut Parser) {
    with_no_struct(p, true, |p| {
        if p.at(LET_KW) {
            let m = p.start();
            p.bump(LET_KW);
            pattern(p);
            if p.expect(EQ) {
                expr(p);
            }
            m.complete(p, LET_COND);
        } else {
            head(p);
        }
    });
}

/// The expression before the block of `if`, `while` or `for`. A block or an
/// `if` here is wrapped as if parenthesized, so that no block or `else`
/// branch of the head is a child of the construct it heads.
fn head(p: &mut Parser) {
    if let Some(e) = expr(p) {
        if matches!(e.kind, BLOCK | IF_EXPR) {
            e.precede(p).complete(p, PAREN_EXPR);
        }
    }
}

fn if_expr(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    p.bump(IF_KW);
    cond(p);
    body_block(p);
    if p.at(ELSE_KW) {
        p.bump(ELSE_KW);
        if p.at(IF_KW) {
            guarded(p, |p| Some(if_expr(p)));
        } else {
            body_block(p);
        }
    }
    m.complete(p, IF_EXPR)
}

fn match_body(p: &mut Parser) {
    p.bump(MATCH_KW);
    with_no_struct(p, true, expr);
    if !p.at(L_BRACE) {
        p.error_expected("`{`");
        return;
    }
    let open = p.cur_span();
    p.bump(L_BRACE);
    delimited(p, true, |p| {
        while !p.at(R_BRACE) && !p.at_eof() {
            let before = p.index();
            let arm = p.start();
            pattern(p);
            if p.at(IF_KW) {
                let g = p.start();
                p.bump(IF_KW);
                expr_no_lambda(p);
                g.complete(p, MATCH_GUARD);
            }
            if p.expect(FAT_ARROW) {
                expr(p);
            }
            arm.complete(p, MATCH_ARM);
            if p.index() == before {
                p.err_and_bump("a match arm");
                continue;
            }
            if p.eat(COMMA) || p.at(R_BRACE) || p.at_nl() {
                continue;
            }
            if p.at(SEMICOLON) {
                semicolon(p, ",");
                continue;
            }
            p.error_expected("`,` or a newline after the match arm");
            skip_line(p);
        }
    });
    p.expect_closing(R_BRACE, open);
}

fn template(p: &mut Parser) {
    p.bump(TEMPLATE_START);
    loop {
        let i = p.start();
        delimited(p, false, |p| {
            expr(p);
            if p.at(COLON) && p.nth(1) == QUESTION {
                p.bump(COLON);
                p.bump(QUESTION);
            }
        });
        i.complete(p, INTERPOLATION);
        match p.current() {
            TEMPLATE_MID => p.bump(TEMPLATE_MID),
            TEMPLATE_END => {
                p.bump(TEMPLATE_END);
                break;
            }
            _ => {
                p.error_expected("`}` closing the template interpolation");
                break;
            }
        }
    }
}

// ---------------------------------------------------------------- types

/// A type, including error unions `E!T`, `E1 | E2!T` and `!T`.
pub(crate) fn ty_full(p: &mut Parser) -> Option<CompletedMarker> {
    if p.at(BANG) {
        let m = p.start();
        p.bump(BANG);
        ty(p);
        return Some(m.complete(p, ERROR_UNION_TYPE));
    }
    let t = ty(p)?;
    if matches!(p.current(), PIPE | BANG) && !p.at_nl() {
        let m = t.precede(p);
        while p.eat(PIPE) {
            ty(p);
        }
        if p.expect(BANG) {
            ty(p);
        }
        return Some(m.complete(p, ERROR_UNION_TYPE));
    }
    Some(t)
}

fn ty(p: &mut Parser) -> Option<CompletedMarker> {
    guarded(p, ty_unguarded)
}

fn ty_unguarded(p: &mut Parser) -> Option<CompletedMarker> {
    let start = p.cur_span().start;
    let m = p.start();
    let kind = match p.current() {
        AMP | AMP_MUT => {
            p.bump_any();
            ty(p);
            REF_TYPE
        }
        L_BRACK => {
            let open = p.cur_span();
            p.bump(L_BRACK);
            if p.eat(R_BRACK) {
                ty(p);
                SLICE_TYPE
            } else {
                delimited(p, false, expr);
                p.expect_closing(R_BRACK, open);
                ty(p);
                ARRAY_TYPE
            }
        }
        L_PAREN => {
            let open = p.cur_span();
            p.bump(L_PAREN);
            delimited(p, false, |p| {
                while !p.at(R_PAREN) && !p.at_eof() {
                    if ty_full(p).is_none() || !p.eat(COMMA) {
                        break;
                    }
                }
            });
            p.expect_closing(R_PAREN, open);
            TUPLE_TYPE
        }
        ESCAPING_KW | PURE_KW | FN_KW => {
            p.eat(ESCAPING_KW);
            p.eat(PURE_KW);
            p.expect(FN_KW);
            if p.at(L_PAREN) {
                let open = p.cur_span();
                p.bump(L_PAREN);
                delimited(p, false, |p| {
                    while !p.at(R_PAREN) && !p.at_eof() {
                        if ty_full(p).is_none() || !p.eat(COMMA) {
                            break;
                        }
                    }
                });
                p.expect_closing(R_PAREN, open);
            } else {
                p.error_expected("`(`");
            }
            thin_arrow(p);
            if is_type_start(p.current()) && !p.at_nl() {
                let r = p.start();
                ty_full(p);
                r.complete(p, RET_TYPE);
            }
            FN_TYPE
        }
        DYN_KW => {
            p.bump(DYN_KW);
            path_type(p);
            while p.at(PLUS) && !p.at_nl() {
                p.bump(PLUS);
                path_type(p);
            }
            DYN_TYPE
        }
        IDENT | SELF_TYPE_KW => {
            m.abandon(p);
            let t = path_type(p);
            return Some(optional_suffix(p, t, start));
        }
        _ => {
            m.abandon(p);
            p.error_expected("a type");
            return None;
        }
    };
    let t = m.complete(p, kind);
    Some(optional_suffix(p, t, start))
}

/// `T?`: not Mobius syntax (E0014); parsed for recovery.
fn optional_suffix(p: &mut Parser, mut t: CompletedMarker, start: usize) -> CompletedMarker {
    // One diagnostic and one fix for the whole run: `T??` is `Option<Option<T>>`.
    let first = p.cur_span();
    let ty = p.src[start..first.start].trim_end().to_string();
    let mut depth = 0;
    let mut end = first.start;
    let base = p.depth;
    while matches!(p.current(), QUESTION | QQ) && !p.at_nl() {
        if !nest(p) {
            break;
        }
        depth += if p.at(QQ) { 2 } else { 1 };
        end = p.cur_span().end;
        let m = t.precede(p);
        p.bump_any();
        t = m.complete(p, ERROR);
    }
    p.depth = base;
    if depth > 0 {
        let fixed = format!("{}{ty}{}", "Option<".repeat(depth), ">".repeat(depth));
        p.push_diag(
            Diagnostic::error("E0014", "Mobius has no optional types", first.start..end)
                .with_note("a value that may be missing is an `Option<T>` (`Some(value)` or `None`), handled with `match` (spec §9)")
                .with_fix(
                    format!("use `{fixed}`"),
                    Applicability::MaybeIncorrect,
                    vec![Edit {
                        span: start..end,
                        replacement: fixed,
                    }],
                ),
        );
    }
    t
}

fn path_type(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    let pm = p.start();
    if !p.eat(IDENT) && !p.eat(SELF_TYPE_KW) {
        p.error_expected("a type name");
    }
    loop {
        if p.at(DOT) && p.nth(1) == IDENT {
            p.bump(DOT);
            p.bump(IDENT);
        } else if p.at(COLON2) && p.nth(1) == IDENT {
            colon2(p);
            p.bump(IDENT);
        } else {
            break;
        }
    }
    pm.complete(p, PATH);
    if p.at(LT) && !p.at_nl() {
        generic_args(p);
    }
    m.complete(p, PATH_TYPE)
}

// ---------------------------------------------------------------- patterns

pub(crate) fn pattern(p: &mut Parser) -> Option<CompletedMarker> {
    let mut lhs = pattern_single(p)?;
    let base = p.depth;
    while p.at(PIPE) {
        if !nest(p) {
            break;
        }
        let m = lhs.precede(p);
        p.bump(PIPE);
        pattern_single(p);
        lhs = m.complete(p, OR_PAT);
    }
    p.depth = base;
    Some(lhs)
}

fn is_literal(k: SyntaxKind) -> bool {
    matches!(
        k,
        INT | FLOAT | STRING | RAW_STRING | CHAR | TRUE_KW | FALSE_KW
    )
}

/// A tuple pattern. Parentheses around one pattern are that pattern.
fn paren_pattern(p: &mut Parser) -> SyntaxKind {
    let open = p.cur_span();
    p.bump(L_PAREN);
    let kind = delimited(p, false, |p| {
        let first = p.event();
        if p.at(R_PAREN) {
            return TUPLE_PAT;
        }
        let Some(one) = pattern_or_rest(p, false) else {
            return TUPLE_PAT;
        };
        if p.at(R_PAREN) && one.kind != REST_PAT {
            one.dissolve(p, first);
            return one.kind;
        }
        if p.eat(COMMA) {
            patterns(p, R_PAREN, false);
        }
        TUPLE_PAT
    });
    p.expect_closing(R_PAREN, open);
    kind
}

fn pattern_list(p: &mut Parser, close: SyntaxKind, allow_rest_ident: bool) {
    let open = p.cur_span();
    p.bump_any();
    delimited(p, false, |p| patterns(p, close, allow_rest_ident));
    p.expect_closing(close, open);
}

fn patterns(p: &mut Parser, close: SyntaxKind, allow_rest_ident: bool) {
    while !p.at(close) && !p.at_eof() {
        if pattern_or_rest(p, allow_rest_ident).is_none() || !p.eat(COMMA) {
            break;
        }
    }
}

fn pattern_or_rest(p: &mut Parser, allow_rest_ident: bool) -> Option<CompletedMarker> {
    if p.at(DOT2) {
        let r = p.start();
        p.bump(DOT2);
        Some(r.complete(p, REST_PAT))
    } else if p.at(DOT3) && allow_rest_ident {
        let r = p.start();
        p.bump(DOT3);
        p.expect(IDENT);
        Some(r.complete(p, REST_PAT))
    } else {
        pattern(p)
    }
}

fn pattern_single(p: &mut Parser) -> Option<CompletedMarker> {
    guarded(p, pattern_single_unguarded)
}

fn pattern_single_unguarded(p: &mut Parser) -> Option<CompletedMarker> {
    let m = p.start();
    let kind = match p.current() {
        UNDERSCORE => {
            p.bump(UNDERSCORE);
            WILDCARD_PAT
        }
        k if k == MINUS || is_literal(k) => {
            p.eat(MINUS);
            p.bump_any();
            if matches!(p.current(), DOT2 | DOT2EQ) {
                p.bump_any();
                p.eat(MINUS);
                if is_literal(p.current()) {
                    p.bump_any();
                } else {
                    p.error_expected("a literal");
                }
                RANGE_PAT
            } else {
                LITERAL_PAT
            }
        }
        VAR_KW => {
            p.bump(VAR_KW);
            p.expect(IDENT);
            IDENT_PAT
        }
        OK_KW => {
            p.bump(OK_KW);
            if p.at(L_PAREN) {
                pattern_list(p, R_PAREN, false);
            } else {
                p.error_expected("`(`");
            }
            OK_PAT
        }
        ERROR_KW => {
            p.bump(ERROR_KW);
            if p.at(DOT) {
                p.bump(DOT);
                path(p);
                if p.at(L_PAREN) {
                    pattern_list(p, R_PAREN, false);
                }
                ERROR_CASE_PAT
            } else {
                p.expect(IDENT);
                ERROR_BIND_PAT
            }
        }
        L_BRACE => {
            let open = p.cur_span();
            p.bump(L_BRACE);
            delimited(p, false, |p| {
                while !p.at(R_BRACE) && !p.at_eof() {
                    if p.at(DOT2) {
                        let r = p.start();
                        p.bump(DOT2);
                        r.complete(p, REST_PAT);
                    } else if p.at(IDENT) {
                        let f = p.start();
                        p.bump(IDENT);
                        if p.eat(COLON) {
                            pattern(p);
                        }
                        f.complete(p, FIELD_PAT);
                    } else {
                        p.error_expected("a field name or `..`");
                        break;
                    }
                    if !p.eat(COMMA) {
                        break;
                    }
                }
            });
            p.expect_closing(R_BRACE, open);
            STRUCT_PAT
        }
        L_PAREN => paren_pattern(p),
        L_BRACK => {
            pattern_list(p, R_BRACK, true);
            SLICE_PAT
        }
        IDENT | SELF_TYPE_KW => {
            if at_ident_text(p, 0, "mut") && p.nth(1) == IDENT {
                mut_binding(p, None, "var ");
                p.bump(IDENT);
                IDENT_PAT
            } else if matches!(p.nth(1), DOT | L_PAREN | COLON2) {
                path(p);
                if p.at(L_PAREN) {
                    pattern_list(p, R_PAREN, false);
                }
                CASE_PAT
            } else {
                p.bump_any();
                IDENT_PAT
            }
        }
        _ => {
            m.abandon(p);
            p.error_expected("a pattern");
            return None;
        }
    };
    Some(m.complete(p, kind))
}
