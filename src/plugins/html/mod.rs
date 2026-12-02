//! Raw html syntax (block and inline), part of CommonMark standard.
//!
//! This feature is separated from cmark because it is unsafe to enable by
//! default (due to lack of any kind of html sanitization).
//!
//! You can enable it if you're:
//!  - looking for strict CommonMark compatibility
//!  - only have trusted input (i.e. writing markdown yourself)
//!  - or took some care to sanitize html yourself
//!
//! ```rust
//! let md = &mut markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(md);
//! markdown_it::plugins::html::add(md);
//!
//! let html = md.render("hello<br>world");
//! assert_eq!(html.trim(), r#"<p>hello<br>world</p>"#);
//! ```

pub mod html_block;
pub mod html_inline;
mod utils;

pub(crate) use self::utils::anchor_delta;
use crate::MarkdownIt;

/// Register both raw HTML inline and block syntax rules.
pub fn add(md: &mut MarkdownIt) {
    html_inline::add(md);
    html_block::add(md);
}
