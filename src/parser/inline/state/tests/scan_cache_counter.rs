use std::cell::Cell;

thread_local! {
    static CACHE_CREATIONS: Cell<usize> = const { Cell::new(0) };
}

pub(in crate::parser::inline::state) fn record_creation() {
    CACHE_CREATIONS.set(CACHE_CREATIONS.get() + 1);
}

pub(in crate::parser::inline::state) fn take() -> usize {
    CACHE_CREATIONS.replace(0)
}
