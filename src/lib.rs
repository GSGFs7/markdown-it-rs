//! A Rust-native, AST-first Markdown parser with
//! [markdown-it.js](https://github.com/markdown-it/markdown-it)-compatible rendering.
//!
//! `markdown-it-rs` parses Markdown into a mutable, typed arena AST ([`document::Document`])
//! and renders it through pluggable format renderers ([`render::RendererRegistry`]).
//! Everything—including CommonMark itself—is implemented as a plugin.
//!
//! ## Quick start
//!
//! [`MarkdownIt::new`] uses [`presets::Preset::MarkdownItDefault`] (CommonMark plus
//! tables and strikethrough, with raw HTML disabled):
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//!
//! let md = MarkdownIt::new();
//! assert_eq!(
//!     md.render("Hello **world**!"),
//!     "<p>Hello <strong>world</strong>!</p>\n",
//! );
//! ```
//!
//! To assemble a custom dialect, start from [`MarkdownIt::empty`] (or pick another
//! [`presets::Preset`]) and add only the [`plugins`] you want:
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it::plugins::{cmark, extra};
//!
//! let mut md = MarkdownIt::empty();
//! cmark::add(&mut md);
//! extra::tables::add(&mut md);
//! extra::tasklist::add(&mut md);
//! extra::footnote::add(&mut md);
//! ```
//!
//! ## Extending the parser
//!
//! - Use [`plugin`] ([`plugin::PluginSpec`]) for most custom syntax and AST transforms.
//! - Use [`parser`] (`CoreRule` / `BlockRule` / `InlineRule`) when you need low-level
//!   control over scanning or parser state.
//! - Browse [`plugins`] for ready-to-use bundled syntax plugins.
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it::plugin::{PairOptions, PluginSpec};
//!
//! #[derive(Debug)]
//! struct Spoiler;
//!
//! let pair = PairOptions::new("||", "||").allow_empty(false);
//! let spoiler = PluginSpec::new("spoiler")
//!     .inline_container::<Spoiler>()
//!     .marker('|')
//!     .parse(move |cx| {
//!         cx.consume_part(&pair)?;
//!         Some(Spoiler)
//!     })
//!     .render_html(|_, html| {
//!         let children = html.render_children();
//!         html.element("span").class("spoiler").raw(children);
//!     })
//!     .finish();
//!
//! let md = MarkdownIt::builder().plugin(spoiler).build();
//! assert_eq!(
//!     md.render("Answer: ||**42**||"),
//!     "<p>Answer: <span class=\"spoiler\"><strong>42</strong></span></p>\n",
//! );
//! ```
//!
//! ## Feature flags
//!
//! | Feature | Default | Description |
//! | --- | :---: | --- |
//! | `linkify` | yes | Auto-linkify bare URLs and email addresses (`plugins::extra::linkify`). |
//! | `sourcemap` | no | Record source byte ranges on AST nodes (`common::sourcemap`, `plugins::sourcepos`). |
//! | `limn` | no | HTML code highlighting with Limn (`plugins::extra::limn`). |
//! | `syntect` | no | Syntax highlighting for code blocks (`plugins::extra::syntect`). |
//! | `katex` | no | KaTeX HTML rendering for [`plugins::extra::math`]. |
//! | `cli` | no | Builds the `markdown-it` command-line binary. |
// for bragging rights
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]
//
// useful asserts that's off by default
#![warn(clippy::manual_assert)]
#![warn(clippy::semicolon_if_nothing_returned)]
#![warn(clippy::dbg_macro)]
#![warn(clippy::todo)]
#![warn(clippy::unimplemented)]
//
// these are often intentionally not collapsed for readability
#![allow(clippy::collapsible_else_if)]
#![allow(clippy::collapsible_if)]
#![allow(clippy::collapsible_match)]
//
#![warn(unreachable_pub)]
#![warn(elided_lifetimes_in_paths)]
#![warn(rustdoc::broken_intra_doc_links)]
#![warn(rustdoc::private_intra_doc_links)]
#![warn(rustdoc::bare_urls)]

pub mod common;
pub mod document;
pub mod links;
mod markdown_it;
pub mod parser;
pub mod plugin;
pub mod plugins;
pub mod presets;
pub mod reference;
pub mod render;

pub use markdown_it::MarkdownIt;
