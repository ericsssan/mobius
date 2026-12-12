//! Every code block in docs/spec.md parses without panicking and losslessly.
//! (Many blocks are fragments or deliberately invalid, so errors are allowed.)

#[test]
fn spec_code_blocks_parse_losslessly() {
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/spec.md"))
        .unwrap();
    let mut blocks = 0;
    let mut in_block = false;
    let mut cur = String::new();
    for line in spec.lines() {
        if line.trim_start().starts_with("```") {
            if in_block {
                let parse = mobius_syntax::parse(&cur);
                assert_eq!(parse.syntax().to_string(), cur);
                // Also as a function body, where statements are allowed.
                let body = format!("fn f() {{\n{cur}}}\n");
                assert_eq!(mobius_syntax::parse(&body).syntax().to_string(), body);
                blocks += 1;
                cur.clear();
            }
            in_block = !in_block;
        } else if in_block {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    assert!(blocks > 30, "found only {blocks} blocks");
}
