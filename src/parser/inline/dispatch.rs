//! Compiled inline rule dispatch tables and rule runner adapters.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::text_scanner::TextScannerImpl;
use super::{InlineRule, InlineState, TextScanner, helpers};
#[cfg(debug_assertions)]
use crate::parser::debug::RuleDiagnostics;
use crate::parser::rule::RegisteredRule;

pub(crate) type InlineCheckFn = fn(&mut InlineState<'_>) -> Option<usize>;
pub(crate) type InlineRunFn =
    fn(&mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)>;

pub(super) type DynamicCheckFn = dyn Fn(&mut InlineState<'_>) -> Option<usize> + Send + Sync;
pub(super) type DynamicRunFn =
    dyn Fn(&mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> + Send + Sync;

#[derive(Clone)]
pub(crate) enum InlineCheckRunner {
    Static(InlineCheckFn),
    Dynamic(Arc<DynamicCheckFn>),
}

impl InlineCheckRunner {
    #[inline]
    pub(crate) fn call(&self, state: &mut InlineState<'_>) -> Option<usize> {
        match self {
            Self::Static(check) => check(state),
            Self::Dynamic(check) => check(state),
        }
    }
}

impl std::fmt::Debug for InlineCheckRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Static(_) => "Static",
            Self::Dynamic(_) => "Dynamic",
        })
    }
}

#[derive(Clone)]
pub(crate) enum InlineRunRunner {
    Static(InlineRunFn),
    Dynamic(Arc<DynamicRunFn>),
}

impl std::fmt::Debug for InlineRunRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Static(_) => "Static",
            Self::Dynamic(_) => "Dynamic",
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct InlineRuleFns {
    pub(crate) run: InlineRunRunner,
    pub(crate) check: InlineCheckRunner,
    pub(crate) marker: char,
    /// Identifies the built-in `TextScanner` for literal scans and dispatch.
    pub(crate) literal: bool,
}

impl InlineRuleFns {
    pub(super) fn of<T: InlineRule>() -> RegisteredRule<Self> {
        let literal = std::any::TypeId::of::<T>() == std::any::TypeId::of::<TextScanner>();
        let fns = Self {
            run: InlineRunRunner::Static(T::run),
            check: InlineCheckRunner::Static(T::check),
            marker: T::MARKER,
            literal,
        };
        #[cfg(debug_assertions)]
        let fns = (std::any::type_name::<T>().into(), fns);
        fns
    }

    /// Whether this rule can be considered for the given current character.
    #[inline]
    pub(crate) fn matches_marker(&self, ch: char) -> bool {
        self.marker == '\0' || self.marker == ch
    }
}

#[derive(Debug)]
pub(crate) struct RuleSet {
    pub(super) rules: RuleDispatch,
    #[cfg(debug_assertions)]
    diagnostics: RuleDiagnostics,
    text_scanner: TextScannerImpl,
    /// Whether a `TextScanner` wildcard is the first compiled rule.
    leading_text_scanner: bool,
    link_rule_flags: helpers::full_link::LinkRuleFlags,
}

impl RuleSet {
    pub(super) fn compile(
        entries: Vec<RegisteredRule<InlineRuleFns>>,
        compile_link_flags: impl FnOnce(bool) -> helpers::full_link::LinkRuleFlags,
    ) -> Self {
        #[cfg(debug_assertions)]
        let (diagnostics, entries) = RuleDiagnostics::split(entries);

        let leading_text_scanner = entries
            .first()
            .is_some_and(|rule| rule.literal && rule.marker == '\0');
        debug_assert!(
            !entries.first().is_some_and(|rule| rule.literal) || leading_text_scanner,
            "a literal rule must be the TextScanner wildcard"
        );

        // `TextScanner` itself is not a stop marker for its own scan.
        let text_scanner = TextScannerImpl::compile(
            entries
                .iter()
                .filter(|rule| !rule.literal)
                .map(|rule| rule.marker)
                .collect(),
        );
        let rules = RuleDispatch::new(entries);
        let link_rule_flags = compile_link_flags(rules.has_marker('[') && rules.has_marker(']'));
        Self {
            rules,
            #[cfg(debug_assertions)]
            diagnostics,
            text_scanner,
            leading_text_scanner,
            link_rule_flags,
        }
    }

    #[cfg(all(test, debug_assertions))]
    pub(crate) fn rule_names(&self) -> impl Iterator<Item = &str> {
        self.diagnostics.names()
    }

    /// Display name of the rule at compiled index `index`.
    #[cfg(debug_assertions)]
    #[inline]
    pub(super) fn rule_name(&self, index: usize) -> &str {
        self.diagnostics.name(index)
    }

    #[inline]
    pub(in crate::parser::inline) fn link_rule_flags(&self) -> helpers::full_link::LinkRuleFlags {
        self.link_rule_flags
    }

    pub(crate) fn text_scanner(&self) -> &TextScannerImpl {
        &self.text_scanner
    }

    pub(crate) fn leading_text_scanner(&self) -> bool {
        self.leading_text_scanner
    }

    /// Whether a rule is registered for `marker` specifically.
    pub(crate) fn has_marker(&self, marker: char) -> bool {
        self.rules.has_marker(marker)
    }

    /// Whether a wildcard rule other than `TextScanner` must see every character.
    pub(crate) fn has_opaque_wildcard(&self) -> bool {
        self.rules.opaque_wildcard
    }

    pub(crate) fn wildcard_count(&self) -> usize {
        self.rules.wildcard_count
    }
}

/// Candidate lists contain rule indices in compiled order, including any
/// intervening wildcard rules. Registered markers have their own range;
/// unregistered markers share the `wildcard` prefix.
#[derive(Debug)]
pub(super) struct RuleDispatch {
    pub(super) entries: Vec<InlineRuleFns>,
    indices: Vec<usize>,
    /// Candidate range for markers without a registered rule.
    wildcard: Range<usize>,
    ascii: Box<[Range<usize>; 128]>,
    unicode: HashMap<char, Range<usize>>,
    pub(super) wildcard_count: usize,
    opaque_wildcard: bool,
}

impl RuleDispatch {
    fn new(entries: Vec<InlineRuleFns>) -> Self {
        let mut indices = Vec::new();
        let mut wildcard_count = 0;
        let mut opaque_wildcard = false;
        let mut ascii_markers = [false; 128];
        let mut unicode = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            match entry.marker {
                '\0' => {
                    indices.push(index);
                    wildcard_count += 1;
                    opaque_wildcard |= !entry.literal;
                }
                marker if marker.is_ascii() => ascii_markers[marker as usize] = true,
                marker => {
                    unicode.entry(marker).or_insert(0..0);
                }
            }
        }

        let candidates = |marker| {
            entries
                .iter()
                .enumerate()
                .filter(move |(_, entry)| entry.matches_marker(marker))
                .map(|(index, _)| index)
        };
        let wildcard = 0..indices.len();
        let mut ascii = Box::new(std::array::from_fn(|_| wildcard.clone()));
        for (marker, registered) in ascii_markers.into_iter().enumerate() {
            if registered {
                let start = indices.len();
                indices.extend(candidates(char::from(marker as u8)));
                ascii[marker] = start..indices.len();
            }
        }
        for (&marker, range) in &mut unicode {
            let start = indices.len();
            indices.extend(candidates(marker));
            *range = start..indices.len();
        }

        Self {
            entries,
            indices,
            wildcard,
            ascii,
            unicode,
            wildcard_count,
            opaque_wildcard,
        }
    }

    /// Candidate rule indices for the current character, in compiled order.
    #[inline]
    pub(super) fn candidates(&self, marker: char) -> &[usize] {
        let range = if marker.is_ascii() {
            &self.ascii[marker as usize]
        } else if self.unicode.is_empty() {
            &self.wildcard
        } else {
            self.unicode_range(marker)
        };
        &self.indices[range.clone()]
    }

    #[inline]
    pub(super) fn has_marker(&self, marker: char) -> bool {
        if marker.is_ascii() {
            // Registered markers have a dedicated range; unregistered markers
            // share the wildcard range.
            self.ascii[marker as usize] != self.wildcard
        } else {
            self.unicode.contains_key(&marker)
        }
    }

    #[inline(never)]
    fn unicode_range(&self, marker: char) -> &Range<usize> {
        self.unicode.get(&marker).unwrap_or(&self.wildcard)
    }
}
