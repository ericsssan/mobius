//! Mobius compiler: `mobius-ir` (stub; no logic yet).

/// Name of this compiler component.
pub const COMPONENT: &str = "ir";

#[cfg(test)]
mod tests {
    #[test]
    fn component_name() {
        assert_eq!(super::COMPONENT, "ir");
    }
}
