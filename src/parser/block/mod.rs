//! Block rule chain
mod contract;
#[cfg(debug_assertions)]
mod debug;
mod dispatch;
mod document;
mod lines;
mod parser;
mod rule;
mod state;

pub(crate) use self::dispatch::{BlockCheckFn, BlockRuleFns, BlockRuleSet};
pub(crate) use self::document::parse_document;
pub(crate) use self::lines::{LineOffset, build_line_offsets, find_indent_of_from_column};
pub use self::parser::BlockParserRule;
pub use self::rule::*;
pub use self::state::{BlockInterrupt, BlockState, NestedBlockStop};
use crate::MarkdownIt;
use crate::common::RuleMark;
use crate::common::ruler::Ruler;
use crate::parser::rule::RegisteredRule;

/// Register the core rule that drives block parsing.
pub fn add(md: &mut MarkdownIt) {
    parser::add(md);
}

/// Block-level rule chain used while building the document structure.
///
/// Rules are tried in order until one matches. Register rules with
/// [`add_rule`](Self::add_rule) and position them with the returned
/// [`RuleBuilder`]. The built-in chain is installed by
/// [`MarkdownIt::empty`](crate::MarkdownIt::empty).
#[derive(Debug)]
pub struct BlockParser {
    ruler: Ruler<RuleMark, RegisteredRule<BlockRuleFns>, BlockRuleSet>,
}

impl Default for BlockParser {
    fn default() -> Self {
        Self {
            ruler: Ruler::with_cache(),
        }
    }
}

impl BlockParser {
    /// Create an empty block rule chain.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a block syntax rule.
    ///
    /// The returned [`RuleBuilder`] positions the rule relative to existing
    /// rules. Names from [`BlockRule::NAMES`] become ordering aliases.
    pub fn add_rule<T: BlockRule>(&mut self) -> RuleBuilder<'_> {
        let item = self.ruler.add(RuleMark::of::<T>(), BlockRuleFns::of::<T>());
        for name in T::NAMES {
            item.alias(RuleMark::named(*name));
        }
        RuleBuilder::new(item)
    }

    /// Return whether a rule of type `T` is currently registered.
    pub fn has_rule<T: BlockRule>(&self) -> bool {
        self.ruler.contains(RuleMark::of::<T>())
    }

    /// Remove the rule of type `T`, if present.
    pub fn remove_rule<T: BlockRule>(&mut self) {
        self.ruler.remove(RuleMark::of::<T>());
    }

    pub(crate) fn rules(&self) -> &BlockRuleSet {
        self.ruler.get_or_compile(BlockRuleSet::compile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, NodeId, Root};

    #[derive(Debug, Default)]
    struct Trace(Vec<&'static str>);

    struct AsciiRule;
    impl BlockRule for AsciiRule {
        const MARKERS: &'static [char] = &['!'];

        fn check(state: &mut BlockState<'_>) -> Option<()> {
            state.root_ext.get_or_insert_default::<Trace>().0.push("!");
            None
        }

        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            state.root_ext.get_or_insert_default::<Trace>().0.push("!");
            None
        }
    }

    struct UnicodeRule;
    impl BlockRule for UnicodeRule {
        const MARKERS: &'static [char] = &['§'];

        fn check(state: &mut BlockState<'_>) -> Option<()> {
            state.root_ext.get_or_insert_default::<Trace>().0.push("§");
            None
        }

        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            state.root_ext.get_or_insert_default::<Trace>().0.push("§");
            None
        }
    }

    struct WildcardRule;
    impl BlockRule for WildcardRule {
        fn check(state: &mut BlockState<'_>) -> Option<()> {
            state.root_ext.get_or_insert_default::<Trace>().0.push("*");
            None
        }

        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            state.root_ext.get_or_insert_default::<Trace>().0.push("*");
            None
        }
    }

    struct NonInterruptingRule;
    impl BlockRule for NonInterruptingRule {
        const MARKERS: &'static [char] = &['!'];
        const CAN_INTERRUPT: bool = false;

        fn check(state: &mut BlockState<'_>) -> Option<()> {
            state
                .root_ext
                .get_or_insert_default::<Trace>()
                .0
                .push("no-int-check");
            None
        }

        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            state
                .root_ext
                .get_or_insert_default::<Trace>()
                .0
                .push("no-int-run");
            None
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn diagnostic_names_follow_sorted_candidates_after_recompilation() {
        let mut md = MarkdownIt::empty();
        md.block.add_rule::<WildcardRule>().after_named("first");
        assert_eq!(
            md.block.rules().rule_name(0),
            std::any::type_name::<WildcardRule>()
        );
        md.block.add_rule::<AsciiRule>().alias_named("first");
        let rules = md.block.rules();
        let names: Vec<_> = rules
            .run_candidates("!")
            .iter()
            .map(|&(index, _)| rules.rule_name(index))
            .collect();
        assert_eq!(
            names,
            [
                std::any::type_name::<AsciiRule>(),
                std::any::type_name::<WildcardRule>()
            ]
        );
    }

    #[test]
    fn marker_dispatch_filters_ascii_unicode_and_preserves_order() {
        let mut md = MarkdownIt::empty();
        md.block.add_rule::<AsciiRule>();
        md.block.add_rule::<WildcardRule>().after::<AsciiRule>();
        md.block.add_rule::<UnicodeRule>().after::<WildcardRule>();
        md.block
            .add_rule::<NonInterruptingRule>()
            .after::<UnicodeRule>();

        // Force compilation, then mutate later to verify cache invalidation.
        assert_eq!(md.block.rules().run_candidates("plain").len(), 1);
        assert_eq!(md.block.rules().run_candidates("中文").len(), 1);
        assert_eq!(md.block.rules().run_candidates("!bang").len(), 3);
        assert_eq!(md.block.rules().run_candidates("§sec").len(), 2);

        // Verify `check` execution order, unregistered Unicode fallback, and `CAN_INTERRUPT = false`.
        let mut doc = Document::new(Root::new());
        let mut state = BlockState::new("!a\n§b\nc\n中", &md, md.block.rules(), &mut doc);
        assert!(!state.test_rules_at_with_interrupt(0, BlockInterrupt::Paragraph));
        assert!(!state.test_rules_at_with_interrupt(1, BlockInterrupt::Paragraph));
        assert!(!state.test_rules_at_with_interrupt(2, BlockInterrupt::Paragraph));
        assert!(!state.test_rules_at_with_interrupt(3, BlockInterrupt::Paragraph));
        assert_eq!(
            state.root_ext.get::<Trace>().unwrap().0,
            ["!", "*", "*", "§", "*", "*"]
        );

        // Verify `run` execution order via `tokenize`, including unregistered Unicode fallback.
        let mut doc = Document::new(Root::new());
        let mut state = BlockState::new("!a\n§b\nc\n中", &md, md.block.rules(), &mut doc);
        state.tokenize();
        assert_eq!(
            state.root_ext.get::<Trace>().unwrap().0,
            ["!", "*", "no-int-run", "*", "§", "*", "*"]
        );

        md.block.remove_rule::<AsciiRule>();
        assert_eq!(md.block.rules().run_candidates("!bang").len(), 2);
    }

    #[test]
    fn commonmark_check_table_is_empty_for_plain_lines() {
        let mut md = MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        crate::plugins::html::add(&mut md);

        let rules = md.block.rules();
        assert!(rules.check_candidates("plain text").is_empty());
        assert!(rules.check_candidates("中文文本").is_empty());
        assert!(!rules.check_candidates("# heading").is_empty());
        assert!(!rules.check_candidates("- list").is_empty());
        assert!(!rules.check_candidates("<div>").is_empty());
    }
}
