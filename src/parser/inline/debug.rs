//! Debug-only rule snapshots and failure diagnostics.

use super::InlineState;
use crate::document::NodeId;

/// Check the debug-only rule invariants; run length is validated by the
/// always-on progress check in [`InlineState::run_rule`].
#[inline]
pub(super) fn run_inline(
    state: &mut InlineState<'_>,
    index: usize,
    run: impl FnOnce(&mut InlineState<'_>) -> Option<(Option<NodeId>, usize)>,
) -> Option<(Option<NodeId>, usize)> {
    let before = (state.pos, state.pos_max);
    let result = run(state);
    assert_eq!(
        state.pos_max,
        before.1,
        "inline rule {} changed the source window\n  at byte {}, window end {}\n  source: {}",
        state.ruleset.rule_name(index),
        before.0,
        before.1,
        crate::common::debug::source_context(state.src.as_ref(), before.0),
    );
    if result.is_none() {
        assert_eq!(
            state.pos,
            before.0,
            "inline rule {} changed cursor on no match\n  at byte {}, window end {}\n  source: {}",
            state.ruleset.rule_name(index),
            before.0,
            before.1,
            crate::common::debug::source_context(state.src.as_ref(), before.0),
        );
    }
    result
}

#[inline]
pub(super) fn check_inline(
    state: &mut InlineState<'_>,
    index: usize,
    check: impl FnOnce(&mut InlineState<'_>) -> Option<usize>,
) -> Option<usize> {
    let pos = state.pos;
    let before = InlineCheckSnapshot::capture(state);
    let matched = check(state);
    assert_eq!(
        before,
        InlineCheckSnapshot::capture(state),
        "inline rule {} check modified cursor or accumulated nodes\n  at byte {}\n  source: {}",
        state.ruleset.rule_name(index),
        pos,
        crate::common::debug::source_context(state.src.as_ref(), pos),
    );
    matched
}

impl InlineState<'_> {
    #[cold]
    #[inline(never)]
    pub(super) fn invalid_run(&self, index: usize, start: usize, len: usize) -> ! {
        let pos = self.pos;
        let pos_max = self.pos_max;
        panic!(
            "inline rule {} reported invalid run length {len} at {pos} (started at {start})\n  at byte {pos}, window end {pos_max}, remaining {} bytes\n  source: {}",
            self.ruleset.rule_name(index),
            pos_max.saturating_sub(pos),
            crate::common::debug::source_context(&self.src, start),
        )
    }

    #[cold]
    #[inline(never)]
    pub(super) fn invalid_check(&self, index: usize, len: usize) -> ! {
        panic!(
            "inline rule {} reported invalid check length {len}\n  at byte {}, remaining {} bytes\n  source: {}",
            self.ruleset.rule_name(index),
            self.pos,
            self.remaining().len(),
            crate::common::debug::source_context(&self.src, self.pos),
        )
    }

    pub(crate) fn diagnostic_context(&self) -> String {
        format!(
            "at byte {}\n  source: {}",
            self.pos,
            crate::common::debug::source_context(&self.src, self.pos)
        )
    }
}

#[derive(Debug, PartialEq)]
struct InlineCheckSnapshot {
    pos: usize,
    pos_max: usize,
    depth: u32,
    nodes: String,
    arena_len: usize,
}

impl InlineCheckSnapshot {
    fn capture(state: &InlineState<'_>) -> Self {
        Self {
            pos: state.pos,
            pos_max: state.pos_max,
            depth: state.depth,
            nodes: state
                .nodes()
                .iter()
                .map(|&id| format!("{:?}", state.document.subtree(id).collect::<Vec<_>>()))
                .collect(),
            arena_len: state.document.len(),
        }
    }
}

#[inline]
pub(super) fn inline_range(source: &str, start: usize, end: usize) {
    debug_assert!(start <= end && end <= source.len());
    debug_assert!(source.is_char_boundary(start) && source.is_char_boundary(end));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MarkdownIt;
    use crate::document::{Root, Text};

    #[test]
    #[should_panic(
        expected = "inline rule bad-inline-check check modified cursor or accumulated nodes\n  at byte 0\n  source: \"xy\""
    )]
    fn inline_check_rejects_cursor_mutation_even_on_no_match() {
        let mut document = crate::document::Document::new(Root::new());
        let md = MarkdownIt::empty();
        let ruleset = super::super::RuleSet::compile(
            vec![(
                "bad-inline-check".into(),
                super::super::InlineRuleFns {
                    run: super::super::InlineRunRunner::Static(|_| None),
                    check: super::super::InlineCheckRunner::Static(|_| None),
                    marker: '\0',
                    literal: false,
                },
            )],
            |_| crate::parser::inline::helpers::full_link::LinkRuleFlags::default(),
        );
        let mut state = InlineState::new(&mut document, "xy", 0, 2, &md, &ruleset, 0, 0);
        check_inline(&mut state, 0, |state| {
            state.pos += 1;
            None
        });
    }

    #[test]
    #[should_panic(expected = "check modified cursor or accumulated nodes")]
    fn inline_check_rejects_node_mutation() {
        let mut document = crate::document::Document::new(Root::new());
        let md = MarkdownIt::empty();
        let ruleset = md.inline.rules();
        let mut state = InlineState::new(&mut document, "x", 0, 1, &md, ruleset, 0, 0);
        check_inline(&mut state, 0, |state| {
            let node = state.document.create_node(Text::new("bad"));
            state.push_node(node);
            Some(1)
        });
    }

    #[test]
    #[should_panic(expected = "check modified cursor or accumulated nodes")]
    fn inline_check_rejects_detached_allocation_on_no_match() {
        let mut document = crate::document::Document::new(Root::new());
        let md = MarkdownIt::empty();
        let ruleset = md.inline.rules();
        let mut state = InlineState::new(&mut document, "x", 0, 1, &md, ruleset, 0, 0);
        check_inline(&mut state, 0, |state| {
            state.document.create_node(Text::new("leaked"));
            None
        });
    }

    #[test]
    #[should_panic(expected = "check modified cursor or accumulated nodes")]
    fn inline_check_rejects_payload_mutation_through_id() {
        let mut document = crate::document::Document::new(Root::new());
        let md = MarkdownIt::empty();
        let ruleset = md.inline.rules();
        let mut state = InlineState::new(&mut document, "x", 0, 1, &md, ruleset, 0, 0);
        let text = state.document.create_node(Text::new("kept"));
        state.push_node(text);
        check_inline(&mut state, 0, |state| {
            let text = state.nodes()[0];
            state
                .document
                .node_mut(text)
                .cast_mut::<Text>()
                .unwrap()
                .set_content("changed");
            None
        });
    }
}
