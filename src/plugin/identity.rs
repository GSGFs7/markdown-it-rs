//! Internal marks for independently scheduled high-level rules.
//!
//! A rule is identified by its owning plugin plus local name; shared
//! dispatchers and pair scanners get no per-rule aliases.

use crate::common::RuleMark;

/// Encode a rule's scope without collisions when names contain separators.
/// Keep this private: only transform marks are part of the public API.
pub(super) fn rule_mark(namespace: &str, plugin: &str, rule: &str) -> RuleMark {
    RuleMark::named(format!(
        "{namespace}:{}:{}:{}{}",
        plugin.len(),
        rule.len(),
        plugin,
        rule
    ))
}

/// Encode an unnamed rule's scope using its unique installer index within a plugin.
pub(super) fn unnamed_rule_mark(namespace: &str, plugin: &str, index: usize) -> RuleMark {
    RuleMark::named(format!(
        "{namespace}-anon:{}:{plugin}:{index}",
        plugin.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::{rule_mark, unnamed_rule_mark};

    #[test]
    fn marks_separate_plugins_rules_and_execution_namespaces() {
        assert_ne!(
            rule_mark("inline", "a", "run"),
            rule_mark("inline", "b", "run")
        );
        assert_ne!(
            rule_mark("inline", "a:b", "c"),
            rule_mark("inline", "a", "b:c")
        );
        assert_ne!(
            rule_mark("inline", "a", "run"),
            rule_mark("transform", "a", "run")
        );
        assert_ne!(
            rule_mark("inline", "雪:", "花"),
            rule_mark("inline", "雪", ":花")
        );
        assert_ne!(
            unnamed_rule_mark("inline", "a", 0),
            unnamed_rule_mark("inline", "a", 1)
        );
        assert_ne!(
            unnamed_rule_mark("inline", "a:1", 2),
            unnamed_rule_mark("inline", "a", 12)
        );
        assert_ne!(
            unnamed_rule_mark("inline", "a", 0),
            rule_mark("inline", "a", "0")
        );
    }
}
