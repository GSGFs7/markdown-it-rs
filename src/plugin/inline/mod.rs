//! High-level inline leaves, containers, and emphasis-style pairs.

mod container;
mod leaf;
mod pair;
mod state;

pub use self::container::{InlineContainerBuilder, InlineContainerPart, InlineContainerState};
pub use self::leaf::InlineLeafBuilder;
pub use self::pair::{InlinePairBuilder, PairDelimiter};
pub use self::state::InlinePluginState;
pub use crate::parser::inline::helpers::paired_span::{
    EscapePolicy,
    NestingPolicy,
    PairMatch,
    PairOptions,
};
