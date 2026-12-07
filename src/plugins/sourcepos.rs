//! Emit `data-sourcepos="start_line:start_col-end_line:end_col"` attributes on rendered HTML
//! (requires the `sourcemap` feature).
//!
//! Enabling `sourcemap` alone records [`SourcePos`] on AST nodes; add this plugin
//! to serialize them to HTML. See [`crate::common::sourcemap`] for offset semantics.
//!
//! ```rust
//! let md = &mut markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(md);
//! markdown_it::plugins::sourcepos::add(md);
//!
//! assert_eq!(
//!     md.render("# hello").trim(),
//!     r#"<h1 data-sourcepos="1:1-1:7">hello</h1>"#,
//! );
//! ```
use crate::MarkdownIt;
use crate::common::sourcemap::{SourcePos, SourceWithLineStarts};
use crate::document::edit::EditBatch;
use crate::document::{Document, StructuralEvent};
use crate::parser::core::{CoreRule, CoreState};

/// Register the core rule that copies recorded [`SourcePos`] ranges to `data-sourcepos` attributes.
pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<SourcePosRule>()
        .after_named("inline")
        .after_named("footnote_tail");
}

const SOURCEPOS_ATTRIBUTE: &str = "data-sourcepos";

fn sourcepos_value(map: SourcePos, mapping: &SourceWithLineStarts) -> String {
    let ((startline, startcol), (endline, endcol)) = map.get_positions(mapping);
    format!("{startline}:{startcol}-{endline}:{endcol}")
}

/// Adds `data-sourcepos` attributes using [`CoreState::source`].
///
/// Rules replacing `state.document` with another input's tree should clear or re-run [`edits`].
#[derive(Debug, Default)]
pub struct SourcePosRule;

impl CoreRule for SourcePosRule {
    const NAMES: &'static [&'static str] = &["sourcepos", "source_pos"];

    fn run(&self, state: &mut CoreState<'_>) {
        let source = state.source();
        let edits = edits(state.document, source);
        edits.commit(state.document);
    }
}

/// Build `data-sourcepos` edits for `document` against normalized `source`, skipping invalid ranges.
pub fn edits(document: &Document, source: &str) -> EditBatch {
    let mapping = SourceWithLineStarts::new(source);
    let mut edits = EditBatch::new();

    for event in document.events(document.root()) {
        let node = match event {
            StructuralEvent::Enter(node) | StructuralEvent::Leaf(node) => node,
            StructuralEvent::Exit(_) => continue,
        };
        if let Some(map) = node.srcmap()
            && let (start, end) = map.get_byte_offsets()
            && source.get(start..end).is_some()
        {
            edits.set_attribute(
                node.id(),
                SOURCEPOS_ATTRIBUTE,
                sourcepos_value(map, &mapping),
            );
        }
    }

    edits
}
