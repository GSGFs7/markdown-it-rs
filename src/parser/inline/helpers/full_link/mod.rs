//! Internal helper for `[link](<to> "stuff")` and prefixed variants (such as
//! `![alt](<src> "title")`).
//!
//! Register bare links with [`add`] and prefixed variants with
//! [`add_prefix_with_options`].
//!
//! Recognition lives in `scan`, which handles brackets and label boundaries
//! itself. It never calls the bracket link rules through the normal inline
//! dispatcher; other constructs are advanced through isolated boundary checks.
//! Confirmed candidates are converted to nodes only afterwards by `candidate`.

use crate::MarkdownIt;
use crate::document::{Document, NodeId};
use crate::parser::inline::{InlineRule, InlineState};

mod cache;
mod candidate;
mod config;
mod reference;
mod scan;
mod target;

pub(crate) use self::cache::LinkScanCache;
use self::candidate::{link_check, link_run};
use self::config::LinkCfg;
#[cfg(feature = "linkify")]
pub(crate) use self::config::MarkdownLinkLabel;
pub(crate) use self::config::{
    IndependentLabelSource,
    InlineTargetFallback,
    LabelContext,
    LinkOptions,
};
pub(in crate::parser::inline) use self::scan::LinkRuleFlags;
pub(crate) use self::target::{ParseLinkFragmentResult, parse_link_destination_cow};

/// Register a link rule with an arena node factory.
///
/// Reference links require a matching entry in the document's
/// [`crate::reference::ReferenceMap`]. Without a match, other inline rules can
/// still parse the input.
pub(crate) fn add<const ENABLE_NESTED: bool>(
    md: &mut MarkdownIt,
    factory: fn(&mut Document, Option<String>, Option<String>) -> NodeId,
) {
    md.ext.insert(LinkCfg::<'\0'> {
        factory,
        options: LinkOptions::default(),
    });
    md.inline.add_rule::<LinkScanner<ENABLE_NESTED>>();
    if !md.inline.has_rule::<LinkScannerEnd>() {
        md.inline.add_rule::<LinkScannerEnd>();
    }
}

/// Register a prefixed rule with explicit parsing behavior.
/// The returned builder can assign syntax-specific names and rule ordering.
pub(crate) fn add_prefix_with_options<const PREFIX: char, const ENABLE_NESTED: bool>(
    md: &mut MarkdownIt,
    options: LinkOptions,
    factory: fn(&mut Document, Option<String>, Option<String>) -> NodeId,
) -> crate::parser::inline::RuleBuilder<'_> {
    md.ext.insert(LinkCfg::<PREFIX> { factory, options });
    if !md.inline.has_rule::<LinkScannerEnd>() {
        md.inline.add_rule::<LinkScannerEnd>();
    }
    md.inline
        .add_rule::<LinkPrefixScanner<PREFIX, ENABLE_NESTED>>()
}

pub(crate) struct LinkScanner<const ENABLE_NESTED: bool>;

impl<const ENABLE_NESTED: bool> InlineRule for LinkScanner<ENABLE_NESTED> {
    const MARKER: char = '[';
    const NAMES: &'static [&'static str] = &["link"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        if context.suppression.bracket_links
            || (!ENABLE_NESTED && context.links.markdown_link_depth > 0)
        {
            return None;
        }

        let config = *context.markdown_it().ext.get::<LinkCfg<'\0'>>()?;
        link_check(
            context,
            ENABLE_NESTED,
            0,
            config.options.inline_target_fallback,
        )
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if state.suppression.bracket_links
            || (!ENABLE_NESTED && state.links.markdown_link_depth > 0)
        {
            return None;
        }

        let config = *state
            .markdown_it()
            .ext
            .get::<LinkCfg<'\0'>>()
            .expect("direct link rule requires an arena node factory");
        link_run(state, ENABLE_NESTED, 0, config.options, config.factory)
    }
}

pub(crate) struct LinkPrefixScanner<const PREFIX: char, const ENABLE_NESTED: bool>;

impl<const PREFIX: char, const ENABLE_NESTED: bool> InlineRule
    for LinkPrefixScanner<PREFIX, ENABLE_NESTED>
{
    const MARKER: char = PREFIX;
    const NAMES: &'static [&'static str] = &["link_prefix"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        if PREFIX == '!' && context.suppression.bracket_links {
            return None;
        }
        if !context.remaining().starts_with(PREFIX) {
            return None;
        }

        let config = *context.markdown_it().ext.get::<LinkCfg<PREFIX>>()?;
        link_check(
            context,
            ENABLE_NESTED,
            PREFIX.len_utf8(),
            config.options.inline_target_fallback,
        )
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if PREFIX == '!' && state.suppression.bracket_links {
            return None;
        }
        if !state.remaining().starts_with(PREFIX) {
            return None;
        }

        let config = *state
            .markdown_it()
            .ext
            .get::<LinkCfg<PREFIX>>()
            .expect("direct prefix rule requires an arena node factory");
        link_run(
            state,
            ENABLE_NESTED,
            PREFIX.len_utf8(),
            config.options,
            config.factory,
        )
    }
}

/// this rule makes sure that parser is stopped on "]" character,
/// but it actually doesn't do anything
pub(crate) struct LinkScannerEnd;

impl InlineRule for LinkScannerEnd {
    const MARKER: char = ']';
    const NAMES: &'static [&'static str] = &["link_end"];

    fn run(_state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        None
    }
}

#[cfg(test)]
mod tests;
