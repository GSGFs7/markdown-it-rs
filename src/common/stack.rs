//! Stack red-zone guard with an outlined cold growth path.
//!
//! Calling `stacker::maybe_grow` or a closure-taking helper directly constructs
//! the closure before the branch and lets LLVM pessimize register allocation on
//! the hot path. Using the [`maybe_grow!`] macro keeps the hot branch
//! closure-free while outlining `stacker::grow` behind `#[cold] #[inline(never)]`.

const STACK_RED_ZONE: usize = 64 * 1024;
const STACK_GROW_SIZE: usize = 1024 * 1024;

#[inline(always)]
pub(crate) fn has_remaining_stack() -> bool {
    stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE)
}

#[cold]
#[inline(never)]
pub(crate) fn grow_cold<R>(f: impl FnOnce() -> R) -> R {
    stacker::grow(STACK_GROW_SIZE, f)
}

/// Run `$body`, growing the stack on an outlined cold path only when remaining
/// stack space falls below the red zone.
macro_rules! maybe_grow {
    ($body:expr) => {{
        if !$crate::common::stack::has_remaining_stack() {
            $crate::common::stack::grow_cold(|| $body)
        } else {
            $body
        }
    }};
}

pub(crate) use maybe_grow;
