//! Inline syntax rules and check sessions.
mod contract;
#[cfg(debug_assertions)]
mod debug;
mod dispatch;
mod document;
pub(crate) mod helpers;
mod mapping;
mod parser;
mod rule;
mod scan_hooks;
mod state;
mod text_scanner;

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
pub(crate) use self::state::LinkContext;
pub use self::text_scanner::TextScanner;
use crate::common::RuleMark;
use crate::common::ruler::Ruler;
use crate::parser::rule::RegisteredRule;

/// Register the core rule and text scanner that drive inline parsing.
pub fn add(md: &mut crate::MarkdownIt) {
    text_scanner::add(md);
    parser::add(md);
}

/// Inline-level tokenizer.
#[derive(Debug)]
pub struct InlineParser {
    ruler: Ruler<RuleMark, RegisteredRule<InlineRuleFns>, RuleSet>,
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

    /// Register an inline syntax rule.
    pub fn add_rule<T: InlineRule>(&mut self) -> RuleBuilder<'_> {
        let item = self
            .ruler
            .add(RuleMark::of::<T>(), InlineRuleFns::of::<T>());
        for name in T::NAMES {
            item.alias(RuleMark::named(*name));
        }
        RuleBuilder::new(item)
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
        label: &str,
        marker: char,
        run: Arc<DynamicRunFn>,
        check: Arc<DynamicCheckFn>,
    ) -> RuleBuilder<'_> {
        let fns = InlineRuleFns {
            run: InlineRunRunner::Dynamic(run),
            check: InlineCheckRunner::Dynamic(check),
            marker,
            literal: false,
        };
        #[cfg(debug_assertions)]
        let fns = (label.to_owned().into(), fns);
        #[cfg(not(debug_assertions))]
        let _ = label;
        let item = self.ruler.add(mark, fns);
        RuleBuilder::new(item)
    }
}
