//! Frequently used Markdown extensions and GFM plugins.
//!
//! - [`strikethrough`] (`~~xxx~~`), [`mark`] (`==xxx==`)
//! - [`tables`], [`tasklist`] (`- [ ] todo`, `- [x] done`)
//! - `linkify` (feature `linkify`), [`beautify_links`]
//! - [`smartquotes`], [`typographer`]
//! - [`footnote`], [`front_matter`], [`heading_anchors`]
//! - [`highlight`] custom HTML code highlighting callback
//! - `limn` HTML code highlighting (feature `limn`)
//! - `syntect` code highlighting (feature `syntect`)
//! - [`math`] (`$...$` / `$$...$$`, feature `katex`)
//!
//! ```rust
//! let md = &mut markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(md);
//! markdown_it::plugins::extra::strikethrough::add(md);
//! markdown_it::plugins::extra::typographer::add(md);
//! markdown_it::plugins::extra::smartquotes::add(md);
//!
//! let html = md.render("hello ~~world~~");
//! assert_eq!(html.trim(), r#"<p>hello <s>world</s></p>"#);
//!
//! let html = md.render(r#"Markdown done "The Right Way(TM)""#);
//! assert_eq!(html.trim(), r#"<p>Markdown done “The Right Way™”</p>"#);
//! ```

pub mod beautify_links;
pub mod footnote;
pub mod front_matter;
pub mod heading_anchors;
pub mod highlight;
#[cfg(feature = "limn")]
pub mod limn;
#[cfg(feature = "linkify")]
pub mod linkify;
pub mod mark;
pub mod math;
pub mod smartquotes;
pub mod strikethrough;
#[cfg(feature = "syntect")]
pub mod syntect;
pub mod tables;
pub mod tasklist;
pub mod typographer;
