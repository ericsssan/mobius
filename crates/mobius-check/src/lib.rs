//! Mobius compiler: `mobius-check` (stub; no logic yet).

/// Name of this compiler component.
pub const COMPONENT: &str = "check";

#[cfg(test)]
mod tests {
    #[test]
    fn component_name() {
        assert_eq!(super::COMPONENT, "check");
    }
}
