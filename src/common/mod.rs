//! Shared foundational utilities used across document, parser, and plugin modules.
//!
//! Includes typed extension sets ([`extset`]), ordered rule storage ([`ruler`]),
//! stable rule/type keys ([`typekey`]), optional source position mapping
//! (`sourcemap`, behind the `sourcemap` feature), and Markdown character/entity
//! helpers ([`utils`]).

pub mod extset;
pub mod ruler;
#[cfg(feature = "sourcemap")]
pub mod sourcemap;
pub mod typekey;
pub mod utils;

pub use typekey::{RuleMark, TypeKey};
