use std::ops::{Deref, DerefMut};

/// Lightweight RAII guard that runs a cleanup closure on drop, preserving
/// unwind-safe state restoration without defining one-off `*Guard` structs.
pub(crate) struct ScopeGuard<T, F: FnOnce(&mut T)> {
    value: T,
    on_drop: Option<F>,
}

impl<T, F: FnOnce(&mut T)> ScopeGuard<T, F> {
    #[inline]
    pub(crate) fn new(value: T, on_drop: F) -> Self {
        Self {
            value,
            on_drop: Some(on_drop),
        }
    }
}

impl<T, F: FnOnce(&mut T)> Deref for ScopeGuard<T, F> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T, F: FnOnce(&mut T)> DerefMut for ScopeGuard<T, F> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl<T, F: FnOnce(&mut T)> Drop for ScopeGuard<T, F> {
    #[inline]
    fn drop(&mut self) {
        if let Some(on_drop) = self.on_drop.take() {
            on_drop(&mut self.value);
        }
    }
}
