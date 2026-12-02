//! Ready-to-use syntax plugins (including CommonMark in [`cmark`]).
//!
//! Add plugins to an empty parser via each module's `add` function:
//!
//! ```rust
//! let md = &mut markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(md);
//! markdown_it::plugins::directives::add(md);
//! markdown_it::plugins::extra::tables::add(md);
//! markdown_it::plugins::html::add(md);
//! # #[cfg(feature = "sourcemap")]
//! markdown_it::plugins::sourcepos::add(md);
//! ```
pub mod cjk_friendly;
pub mod cmark;
pub mod directives;
pub mod extra;
pub mod html;
#[cfg(feature = "sourcemap")]
pub mod sourcepos;
