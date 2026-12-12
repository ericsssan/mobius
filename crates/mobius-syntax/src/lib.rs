//! Mobius compiler: `mobius-syntax` (stub; no logic yet).

/// Name of this compiler component.
pub const COMPONENT: &str = "syntax";

#[cfg(test)]
mod tests {
    #[test]
    fn component_name() {
        assert_eq!(super::COMPONENT, "syntax");
    }
}
