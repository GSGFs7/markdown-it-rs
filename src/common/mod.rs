//! Shared foundational utilities used across document, parser, and plugin modules.
//!
//! Includes typed extension sets ([`extset`]), ordered rule storage ([`ruler`]),
//! stable rule/type keys ([`typekey`]), optional source position mapping
//! (`sourcemap`, behind the `sourcemap` feature), and Markdown character/entity
//! helpers ([`utils`]).

pub mod extset;
pub mod ruler;
mod scope_guard;
#[cfg(feature = "sourcemap")]
pub mod sourcemap;
pub(crate) mod stack;
pub mod typekey;
pub mod utils;

pub(crate) use scope_guard::ScopeGuard;
pub use typekey::{RuleMark, TypeKey};
