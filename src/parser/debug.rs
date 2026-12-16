//! Diagnostic metadata shared by the block and inline dispatchers.

use std::borrow::Cow;

use super::rule::RegisteredRule;

#[derive(Debug)]
pub(super) struct RuleDiagnostics {
    names: Vec<Cow<'static, str>>,
}

impl RuleDiagnostics {
    /// Split names from the sorted functions before building hot dispatch tables.
    pub(super) fn split<F>(entries: Vec<RegisteredRule<F>>) -> (Self, Vec<F>) {
        let (names, functions): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
        debug_assert_eq!(names.len(), functions.len());
        (Self { names }, functions)
    }

    pub(super) fn name(&self, index: usize) -> &str {
        &self.names[index]
    }

    #[cfg(test)]
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|name| name.as_ref())
    }
}
