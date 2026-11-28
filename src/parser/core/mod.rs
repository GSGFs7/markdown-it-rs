//! Core rule chain
mod rule;
mod state;

pub(crate) use rule::CoreRuleRunner;
pub use rule::{CoreRule, RuleBuilder};
pub use state::CoreState;
