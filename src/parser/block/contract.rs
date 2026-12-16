//! Block rule execution. Successful runs must advance within the active window,
//! including in release builds. Debug builds also check the rule's side effects.

use super::BlockState;
use super::dispatch::{BlockCheckFn, BlockRunFn};
use crate::document::NodeId;

impl BlockState<'_> {
    #[inline]
    pub(super) fn run_rule(
        &mut self,
        index: usize,
        run: BlockRunFn,
    ) -> Option<(Option<NodeId>, usize)> {
        let start = self.line;
        #[cfg(debug_assertions)]
        let result = super::debug::run_block(self, index, run)?;
        #[cfg(not(debug_assertions))]
        let result = run(self)?;

        // A rule may rewind the cursor, but its end must still pass the original start.
        let len = result.1;
        let valid = len > 0
            && self.line.checked_add(len).is_some_and(|end| {
                end > start && end <= self.line_max && end <= self.line_offsets.len()
            });
        if !valid {
            self.invalid_run(index, start, len);
        }
        Some(result)
    }

    #[inline]
    pub(super) fn run_check(&mut self, _index: usize, check: BlockCheckFn) -> Option<()> {
        #[cfg(debug_assertions)]
        {
            super::debug::check_block(self, _index, check)
        }
        #[cfg(not(debug_assertions))]
        {
            check(self)
        }
    }

    #[cfg(not(debug_assertions))]
    #[cold]
    #[inline(never)]
    fn invalid_run(&self, index: usize, start: usize, len: usize) -> ! {
        panic!(
            "block rule {index} reported invalid run length {len} at {} (started at {start})",
            self.line
        )
    }
}
