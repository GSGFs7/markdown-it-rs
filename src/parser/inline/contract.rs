//! Inline rule execution. Runs and probes must consume a non-empty UTF-8 span
//! in every build. Debug builds also check the rule's side effects.

use super::{InlineRuleFns, InlineRunRunner, InlineState};
use crate::document::NodeId;

impl InlineState<'_> {
    #[inline(always)]
    pub(super) fn run_rule(
        &mut self,
        index: usize,
        entry: &InlineRuleFns,
    ) -> Option<(Option<NodeId>, usize)> {
        let start = self.pos;
        let run = |state: &mut InlineState<'_>| match &entry.run {
            InlineRunRunner::Static(run) => run(state),
            InlineRunRunner::Dynamic(run) => run(state),
        };
        #[cfg(debug_assertions)]
        let result = super::debug::run_inline(self, index, run)?;
        #[cfg(not(debug_assertions))]
        let result = run(self)?;

        // A rule may rewind the cursor, but its end must still pass the original start.
        let len = result.1;
        let valid = len > 0
            && self.pos.checked_add(len).is_some_and(|end| {
                end > start && end <= self.pos_max && self.src.get(self.pos..end).is_some()
            });
        if !valid {
            self.invalid_run(index, start, len);
        }
        Some(result)
    }

    #[inline(always)]
    pub(super) fn run_check(&mut self, index: usize, entry: &InlineRuleFns) -> Option<usize> {
        let check = |state: &mut InlineState<'_>| entry.check.call(state);
        #[cfg(debug_assertions)]
        let len = super::debug::check_inline(self, index, check)?;
        #[cfg(not(debug_assertions))]
        let len = check(self)?;

        if len == 0 || self.remaining().get(..len).is_none() {
            self.invalid_check(index, len);
        }
        Some(len)
    }

    #[cfg(not(debug_assertions))]
    #[cold]
    #[inline(never)]
    fn invalid_run(&self, index: usize, start: usize, len: usize) -> ! {
        panic!(
            "inline rule {index} reported invalid run length {len} at {} (started at {start})",
            self.pos
        )
    }

    #[cfg(not(debug_assertions))]
    #[cold]
    #[inline(never)]
    fn invalid_check(&self, index: usize, len: usize) -> ! {
        panic!("inline rule {index} reported invalid check length {len}")
    }
}
