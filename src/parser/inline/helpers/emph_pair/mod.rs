//! Internal helper for fixed-length paired delimiters such as `*emphasis*` and
//! `~~strikethrough~~`.
//!
//! External plugins should use [`PluginSpec::inline_pair`](crate::plugin::PluginSpec::inline_pair).
//! Internally, register a pair with [`add_with`] or [`add_with_factory`]:
//! - `MARKER`: delimiter character
//! - `LENGTH`: delimiter length (1–3)
//! - `CAN_SPLIT_WORD`: allow pairs inside words (e.g. `foo*bar*baz` vs `foo_bar_baz`)
//!
//! These rules run after most inline rules, so `` *foo`bar*baz` `` parses as
//! `*foo<code>bar*baz</code>`.

use std::sync::Arc;

use crate::MarkdownIt;
use crate::document::{Document, NodeId};
use crate::parser::inline::InlineParserRule;

mod cleanup;
mod config;
mod scan;
mod stack;

#[cfg(test)]
mod tests;

pub(crate) use self::cleanup::{EmphasisCleanup, fragments_join_children};
pub(crate) use self::config::PairRegistration;
use self::config::{PairConfig, PairFactory};
#[cfg(test)]
pub(crate) use self::scan::EmphPairScanner;
#[cfg(not(test))]
use self::scan::EmphPairScanner;
pub(in crate::parser::inline) use self::scan::flush_unmatched_delimiters;
pub(in crate::parser::inline) use self::stack::PendingDelimiters;

pub(crate) fn add_with<const MARKER: char, const LENGTH: u8, const CAN_SPLIT_WORD: bool>(
    md: &mut MarkdownIt,
    f: fn(&mut Document) -> NodeId,
) {
    register::<MARKER, LENGTH, CAN_SPLIT_WORD>(md, PairFactory::Static(f));
}

/// Like [`add_with`], but accepts a factory that may capture configuration.
///
/// All lengths of a marker must agree on `CAN_SPLIT_WORD`. Captured factories
/// cannot replace an already registered length.
pub(crate) fn add_with_factory<const MARKER: char, const LENGTH: u8, const CAN_SPLIT_WORD: bool>(
    md: &mut MarkdownIt,
    factory: impl Fn(&mut Document) -> NodeId + Send + Sync + 'static,
) {
    register::<MARKER, LENGTH, CAN_SPLIT_WORD>(md, PairFactory::Captured(Arc::new(factory)));
}

pub(crate) fn registration<const MARKER: char>(md: &MarkdownIt) -> PairRegistration {
    let Some(config) = md.ext.get::<PairConfig<MARKER>>() else {
        return PairRegistration::default();
    };
    config.registration()
}

fn register<const MARKER: char, const LENGTH: u8, const CAN_SPLIT_WORD: bool>(
    md: &mut MarkdownIt,
    factory: PairFactory,
) {
    assert!(
        (1..=3).contains(&LENGTH),
        "emph_pair marker length must be 1, 2 or 3"
    );

    let index = LENGTH as usize - 1;
    let mut claim = registration::<MARKER>(md);
    // Keep add_with's behavior of replacing an existing static factory.
    if matches!(factory, PairFactory::Static(_))
        && md
            .ext
            .get::<PairConfig<MARKER>>()
            .is_some_and(|config| config.is_static(index))
    {
        claim.release(index);
    }
    claim.claim(MARKER, LENGTH, CAN_SPLIT_WORD);

    if !md.has_rule::<EmphasisCleanup>() {
        md.add_rule::<EmphasisCleanup>()
            .after::<InlineParserRule>()
            .before_named("linkify")
            .before_named("extra::typographer")
            .before_named("smartquotes")
            .before_all();
    }

    let config = md.ext.get_or_insert_default::<PairConfig<MARKER>>();
    let needs_scanner = config.install(index, CAN_SPLIT_WORD, factory);
    if needs_scanner {
        let builder = md
            .inline
            .add_pair_probe_reusable_rule::<EmphPairScanner<MARKER, CAN_SPLIT_WORD>>();
        if MARKER == '*' || MARKER == '_' {
            builder.alias_named("emphasis");
        } else if MARKER == '~' {
            builder.alias_named("strikethrough");
        }
    }
}
