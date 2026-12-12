//! Mobius compiler: `mobius-codegen` (stub; no logic yet).

/// Name of this compiler component.
pub const COMPONENT: &str = "codegen";

#[cfg(test)]
mod tests {
    #[test]
    fn component_name() {
        assert_eq!(super::COMPONENT, "codegen");
    }
}
