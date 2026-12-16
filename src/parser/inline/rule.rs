use crate::document::NodeId;
use crate::parser::inline::InlineState;

/// An inline-level syntax rule.
///
/// Implement this trait to add a new inline construct (emphasis, code span,
/// link, ...) to an [`InlineParser`](crate::parser::inline::InlineParser).
/// Register it with
/// [`InlineParser::add_rule`](crate::parser::inline::InlineParser::add_rule),
/// then use the returned [`RuleBuilder`] to position it relative to the built-in rules.
/// Document-level transformations belong in a [`CoreRule`](crate::parser::core::CoreRule)
/// ordered after [`InlineParserRule`](crate::parser::inline::InlineParserRule).
///
/// Implement [`run`](InlineRule::run) to match the construct and add nodes to
/// the document. Override [`check`](InlineRule::check) only if the default does
/// not fit.
pub trait InlineRule: 'static {
    /// Character that may begin this construct.
    ///
    /// Use `'\0'` to be considered at every input position. Otherwise the rule
    /// is only considered when the current character matches.
    const MARKER: char;
    /// Extra names identifying this rule, so it can be referenced by name when
    /// ordering rules, e.g. `after_named("emphasis")`.
    const NAMES: &'static [&'static str] = &[];

    /// Probes the current position while scanning boundaries, returning the
    /// number of UTF-8 bytes this construct consumes when it starts here.
    ///
    /// # Contract
    ///
    /// - Inspect only [`InlineState::remaining`], [`InlineState::prev_char`],
    ///   link/nesting context, and parser/root configuration; never assume the
    ///   full inline source extends beyond the current window.
    /// - Return `Some(n)` only when `n > 0` and on a UTF-8 boundary.
    /// - Keep `check` deterministic and free of persistent document mutations:
    ///   it may run multiple times during link-label or paired-span probing,
    ///   its [`on_finish`](InlineState::on_finish) callbacks are never
    ///   executed, and boundary scanners may cache failed suffixes for the
    ///   same window and parsing context.
    /// - Child probes inherit the active link context and share the
    ///   [`MarkdownIt::max_nesting`](crate::MarkdownIt::max_nesting) budget.
    ///
    /// The default calls [`run`](InlineRule::run) and discards the returned
    /// node, which does **not** undo side effects in `state.document` or
    /// `shared_ext`. Override `check` whenever `run` mutates shared state,
    /// allocates child subtrees, or has different matching rules.
    ///
    /// # Panics
    ///
    /// Panics if a match returns a zero length, even in release builds.
    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        let (node, len) = Self::run(state)?;
        if let Some(node) = node {
            state.document.discard_node(node);
        }
        Some(len)
    }

    /// Tries to match this construct at the current position.
    ///
    /// Returns the node to insert (if any) and the number of UTF-8 bytes
    /// consumed. Return `Some((None, n))` to consume `n` bytes without adding a
    /// node, or `None` if the construct does not match.
    ///
    /// Every success, even without a node, must report a length greater than
    /// zero.
    ///
    /// # Panics
    ///
    /// Panics on a zero-length success, even in release builds.
    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)>;
}

crate::parser::rule::rule_builder!(
    InlineRule,
    crate::parser::rule::RegisteredRule<crate::parser::inline::InlineRuleFns>
);
