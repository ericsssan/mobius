//! Mobius compiler: `mobius-diagnostics` (stub; no logic yet).

/// Name of this compiler component.
pub const COMPONENT: &str = "diagnostics";

#[cfg(test)]
mod tests {
    #[test]
    fn component_name() {
        assert_eq!(super::COMPONENT, "diagnostics");
    }
}
