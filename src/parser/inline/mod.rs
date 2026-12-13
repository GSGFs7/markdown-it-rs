//! Inline syntax rules and check sessions.
mod dispatch;
mod document;
pub(crate) mod helpers;
mod mapping;
mod parser;
mod rule;
mod scan_hooks;
mod state;
mod text_scanner;
#[cfg(debug_assertions)]
mod validation;

use std::sync::Arc;

use self::dispatch::{DynamicCheckFn, DynamicRunFn};
pub(crate) use self::dispatch::{InlineCheckRunner, InlineRuleFns, InlineRunRunner, RuleSet};
pub(crate) use self::document::parse_document;
pub use self::mapping::InlineMapping;
pub use self::parser::InlineParserRule;
pub use self::rule::*;
pub(crate) use self::scan_hooks::{
    ScanHook,
    add_filtered_scan_hook,
    scan_hooks_require_scan,
    select_scan_hooks,
};
pub use self::state::InlineState;
pub use self::text_scanner::TextScanner;
use crate::common::RuleMark;
use crate::common::ruler::Ruler;

/// Register the core rule and text scanner that drive inline parsing.
pub fn add(md: &mut crate::MarkdownIt) {
    text_scanner::add(md);
    parser::add(md);
}

/// Inline-level tokenizer.
#[derive(Debug)]
pub struct InlineParser {
    ruler: Ruler<RuleMark, InlineRuleFns, RuleSet>,
}

impl Default for InlineParser {
    fn default() -> Self {
        Self {
            ruler: Ruler::with_cache(),
        }
    }
}

impl InlineParser {
    /// Create an empty inline rule chain.
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn rules(&self) -> &RuleSet {
        self.ruler.get_or_compile(|entries| {
            RuleSet::compile(entries, |has_bracket_markers| {
                helpers::full_link::LinkRuleFlags::compile(self, has_bracket_markers)
            })
        })
    }

    pub(crate) fn has_only_text_rule(&self) -> bool {
        self.ruler.len() == 1 && self.has_rule::<TextScanner>()
    }

    fn add_rule_entry<T: InlineRule>(
        &mut self,
        pair_probe_reusable: bool,
    ) -> &mut crate::common::ruler::RuleItem<RuleMark, InlineRuleFns> {
        let item = self.ruler.add(
            RuleMark::of::<T>(),
            InlineRuleFns::of::<T>(pair_probe_reusable),
        );
        for name in T::NAMES {
            item.alias(RuleMark::named(*name));
        }
        item
    }

    /// Register an inline syntax rule.
    pub fn add_rule<T: InlineRule>(&mut self) -> RuleBuilder<'_> {
        RuleBuilder::new(self.add_rule_entry::<T>(false))
    }

    /// Register a rule whose pair probe only depends on the source window and
    /// pending text, with any scratch data affecting performance only.
    pub(crate) fn add_pair_probe_reusable_rule<T: InlineRule>(&mut self) -> RuleBuilder<'_> {
        RuleBuilder::new(self.add_rule_entry::<T>(true))
    }

    /// Return whether a rule of type `T` is currently registered.
    pub fn has_rule<T: InlineRule>(&self) -> bool {
        self.ruler.contains(RuleMark::of::<T>())
    }

    /// Remove the rule of type `T`, if present.
    pub fn remove_rule<T: InlineRule>(&mut self) {
        self.ruler.remove(RuleMark::of::<T>());
    }

    /// Register a runtime inline rule produced by the high-level plugin API.
    pub(crate) fn add_dynamic_rule(
        &mut self,
        mark: RuleMark,
        marker: char,
        run: Arc<DynamicRunFn>,
        check: Arc<DynamicCheckFn>,
    ) -> RuleBuilder<'_> {
        let item = self.ruler.add(
            mark,
            InlineRuleFns {
                run: InlineRunRunner::Dynamic(run),
                check: InlineCheckRunner::Dynamic(check),
                marker,
                literal: false,
                // Leaves only see the remaining source and configuration.
                // Containers always decline during pair probing.
                pair_probe_reusable: true,
            },
        );
        RuleBuilder::new(item)
    }
}
