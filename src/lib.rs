//! A Rust-native, AST-first Markdown parser with
//! [markdown-it.js](https://github.com/markdown-it/markdown-it)-compatible rendering.
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//!
//! let md = MarkdownIt::new();
//! assert_eq!(
//!     md.render("Hello **world**!"),
//!     "<p>Hello <strong>world</strong>!</p>\n"
//! );
//! ```
//!
//! ## Module layout
//!
//! - [`plugin`] — High-level declarative plugin builder API. Start here for most custom
//!   syntax and transforms.
//! - [`parser`] — Low-level parsing engine and rule extension API.
//! - [`plugins`] — Ready-to-use bundled syntax plugins.
//! - [`document`] / [`render`] — Arena-backed AST, structured editing, and format-specific
//!   rendering.
//! - [`presets`] / [`links`] / [`reference`](mod@reference) / [`common`] — Built-in parser presets,
//!   link validation/normalization policy, reference definitions, and shared utilities.
// for bragging rights
#![forbid(unsafe_code)]
//
// useful asserts that's off by default
#![warn(clippy::manual_assert)]
#![warn(clippy::semicolon_if_nothing_returned)]
//
// these are often intentionally not collapsed for readability
#![allow(clippy::collapsible_else_if)]
#![allow(clippy::collapsible_if)]
#![allow(clippy::collapsible_match)]
//
#![warn(unreachable_pub)]

pub mod common;
pub mod document;
#[doc(hidden)]
pub mod examples;
pub mod links;
mod markdown_it;
pub mod parser;
pub mod plugin;
pub mod plugins;
pub mod presets;
pub mod reference;
pub mod render;

pub use markdown_it::MarkdownIt;
