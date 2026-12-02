//! Highlight syntax (`==text==`), rendered as `<mark>`.
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::mark::add(&mut md);
//!
//! assert_eq!(md.render("==highlighted==").trim(), "<p><mark>highlighted</mark></p>");
//! ```

use crate::MarkdownIt;
use crate::parser::inline::helpers::emph_pair;
use crate::render::{HtmlInlineElementRenderer, TransparentRenderer};

/// AST node for a `==highlighted==` span.
#[derive(Debug)]
pub struct Mark;

/// Register `==...==` highlight parsing and `<mark>` HTML rendering.
pub fn add(md: &mut MarkdownIt) {
    emph_pair::add_with::<'=', 2, true>(md, |document| document.create_node(Mark));
    md.add_renderer::<Mark, _>("html", HtmlInlineElementRenderer("mark"));
    md.add_renderer::<Mark, _>("text", TransparentRenderer);
}

#[cfg(test)]
mod tests {
    use markdown_it::MarkdownIt;

    use crate as markdown_it;

    fn run(input: &str, output: &str) {
        let md = &mut MarkdownIt::empty();
        markdown_it::plugins::cmark::add(md);
        markdown_it::plugins::extra::mark::add(md);
        markdown_it::plugins::extra::strikethrough::add(md);
        let html = md.render(input);
        assert_eq!(html.trim(), output);
    }

    #[test]
    fn mark_simple() {
        run("==highlighted==", "<p><mark>highlighted</mark></p>");
    }

    #[test]
    fn mark_nested() {
        run(
            "==**bold** highlight==",
            "<p><mark><strong>bold</strong> highlight</mark></p>",
        );
    }

    #[test]
    fn mark_multiple() {
        run(
            "==one== and ==two==",
            "<p><mark>one</mark> and <mark>two</mark></p>",
        );
    }

    #[test]
    fn mark_mixed() {
        run(
            "==mark ~~strike~~==",
            "<p><mark>mark <s>strike</s></mark></p>",
        );
    }
}
