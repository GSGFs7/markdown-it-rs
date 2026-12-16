//! Debug-only rule snapshots and failure diagnostics.

use super::{BlockInterrupt, BlockState};
use crate::document::NodeId;

/// Check the debug-only rule invariants; run length is validated by the
/// always-on progress check in [`BlockState::run_rule`].
#[inline]
pub(super) fn run_block(
    state: &mut BlockState<'_>,
    index: usize,
    run: impl FnOnce(&mut BlockState<'_>) -> Option<(Option<NodeId>, usize)>,
) -> Option<(Option<NodeId>, usize)> {
    let before = (state.line, state.line_max);
    let result = run(state);
    assert_eq!(
        state.line_max,
        before.1,
        "block rule {} changed the source window\n  at line {} (window {}..{})\n  source: {}",
        state.rules.rule_name(index),
        before.0,
        state.line_min,
        before.1,
        state.line_source_context(before.0),
    );
    if result.is_none() {
        assert_eq!(
            state.line,
            before.0,
            "block rule {} changed cursor on no match\n  at line {} (window {}..{})\n  source: {}",
            state.rules.rule_name(index),
            before.0,
            state.line_min,
            before.1,
            state.line_source_context(before.0),
        );
    }
    result
}

#[inline]
pub(super) fn check_block(
    state: &mut BlockState<'_>,
    index: usize,
    check: fn(&mut BlockState<'_>) -> Option<()>,
) -> Option<()> {
    let line = state.line;
    let before = BlockCheckSnapshot::capture(state);
    let matched = check(state);
    assert_eq!(
        before,
        BlockCheckSnapshot::capture(state),
        "block rule {} check modified cursor, indentation or accumulated nodes\n  at line {}\n  source: {}",
        state.rules.rule_name(index),
        line,
        state.line_source_context(line),
    );
    matched
}

impl BlockState<'_> {
    #[cold]
    #[inline(never)]
    pub(super) fn invalid_run(&self, index: usize, start: usize, len: usize) -> ! {
        panic!(
            "block rule {} reported invalid run length {len} at {} (started at {start})\n  window {}..{}, remaining {} lines (total {} lines)\n  source: {}",
            self.rules.rule_name(index),
            self.line,
            self.line_min,
            self.line_max,
            self.line_max.saturating_sub(self.line),
            self.line_offsets.len(),
            self.line_source_context(start),
        )
    }

    fn line_source_context(&self, line: usize) -> String {
        let offset = self.line_byte_offset(line).unwrap_or(self.src.len());
        crate::common::debug::source_context(self.src, offset)
    }

    pub(crate) fn diagnostic_context(&self) -> String {
        format!(
            "at line {}\n  source: {}",
            self.line,
            self.line_source_context(self.line)
        )
    }
}

#[derive(Debug, PartialEq)]
struct BlockCheckSnapshot {
    cursor: (
        usize,
        usize,
        usize,
        usize,
        Option<u32>,
        u32,
        bool,
        BlockInterrupt,
    ),
    current_line: Option<(usize, usize, usize, i32)>,
    node_name: &'static str,
    arena_len: usize,
    child_count: usize,
    attrs: crate::document::HtmlAttributes,
    extension_count: usize,
    #[cfg(feature = "sourcemap")]
    srcmap: Option<crate::common::sourcemap::SourcePos>,
}

impl BlockCheckSnapshot {
    fn capture(state: &BlockState<'_>) -> Self {
        Self {
            cursor: (
                state.line,
                state.line_min,
                state.line_max,
                state.blk_indent,
                state.list_indent,
                state.level,
                state.tight,
                state.interrupt,
            ),
            current_line: state.line_offsets.get(state.line).map(|line| {
                (
                    line.line_start(),
                    line.line_end(),
                    line.first_nonspace(),
                    line.indent_nonspace,
                )
            }),
            node_name: state.document.node(state.node).name(),
            arena_len: state.document.len(),
            child_count: state.document.node(state.node).children().len(),
            attrs: state.document.node(state.node).attrs().clone(),
            extension_count: state.document.node(state.node).ext().len(),
            #[cfg(feature = "sourcemap")]
            srcmap: state.document.node(state.node).srcmap(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MarkdownIt;
    use crate::document::Root;

    #[test]
    #[should_panic(
        expected = "block rule bad-block-check check modified cursor, indentation or accumulated nodes\n  at line 0\n  source: \"hello\""
    )]
    fn block_check_rejects_state_mutation_even_on_no_match() {
        let md = MarkdownIt::empty();
        let source = "hello";
        let mut document = crate::document::Document::new(Root::new());
        let rules = crate::parser::block::BlockRuleSet::compile(vec![(
            "bad-block-check".into(),
            crate::parser::block::BlockRuleFns {
                check: |_| None,
                run: |_| None,
                markers: &[],
                can_interrupt: true,
            },
        )]);
        let mut state = BlockState::new(source, &md, &rules, &mut document);
        check_block(&mut state, 0, |state| {
            state.blk_indent += 1;
            None
        });
    }
}
