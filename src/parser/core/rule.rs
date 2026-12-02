use std::fmt;
use std::sync::Arc;

use super::CoreState;

/// A rule in the core rule chain.
pub trait CoreRule: Send + Sync + 'static {
    /// Extra names identifying this rule for ordering, e.g. `after_named("inline")`.
    const NAMES: &'static [&'static str] = &[];

    /// Execute this rule against the document and shared core state.
    fn run(&self, state: &mut CoreState<'_>);
}

type RunFn = dyn Fn(&mut CoreState<'_>) + Send + Sync;

/// Type-erased core rule stored in the ruler.
#[derive(Clone)]
pub(crate) struct CoreRuleRunner {
    run: Arc<RunFn>,
}

impl CoreRuleRunner {
    pub(crate) fn new<T: CoreRule>(rule: T) -> Self {
        Self {
            run: Arc::new(move |state| rule.run(state)),
        }
    }

    /// Build a rule runner from a closure for runtime registration.
    pub(crate) fn from_fn(run: impl Fn(&mut CoreState<'_>) + Send + Sync + 'static) -> Self {
        Self { run: Arc::new(run) }
    }

    pub(crate) fn run(&self, state: &mut CoreState<'_>) {
        (self.run)(state);
    }
}

impl fmt::Debug for CoreRuleRunner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreRuleRunner").finish_non_exhaustive()
    }
}

crate::parser::rule::rule_builder!(CoreRule, CoreRuleRunner);
