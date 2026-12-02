//! GFM strikethrough syntax (`~~text~~`), rendered as `<s>`.
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::strikethrough::add(&mut md);
//!
//! assert_eq!(md.render("~~deleted~~").trim(), "<p><s>deleted</s></p>");
//! ```
use crate::MarkdownIt;
use crate::parser::inline::helpers::emph_pair;
use crate::render::{HtmlInlineElementRenderer, TransparentRenderer};

/// AST node for a `~~strikethrough~~` span.
#[derive(Debug)]
pub struct Strikethrough {
    /// Delimiter character (`'~'`).
    pub marker: char,
}

/// Register `~~...~~` strikethrough parsing and `<s>` HTML rendering.
pub fn add(md: &mut MarkdownIt) {
    emph_pair::add_with::<'~', 2, true>(md, |document| {
        document.create_node(Strikethrough { marker: '~' })
    });
    md.add_renderer::<Strikethrough, _>("html", HtmlInlineElementRenderer("s"));
    md.add_renderer::<Strikethrough, _>("text", TransparentRenderer);
}
