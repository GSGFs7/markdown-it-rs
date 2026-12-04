//! Block-level `.rst` syntax rules.

pub mod definition_list;
pub mod explicit;
pub mod field_list;
pub mod grid_table;
pub mod line_block;
pub mod list;
pub mod literal_or_quote;
pub mod option_list;
pub mod paragraph;
pub mod section;
pub mod simple_table;
pub mod transition;

use markdown_it::MarkdownIt;

/// Register all built-in `.rst` block rules and renderers.
pub fn add(md: &mut MarkdownIt) {
    section::add(md);
    transition::add(md);
    explicit::add(md);
    list::add(md);
    field_list::add(md);
    option_list::add(md);
    line_block::add(md);
    grid_table::add(md);
    simple_table::add(md);
    definition_list::add(md);
    literal_or_quote::add(md);
    paragraph::add(md);
}
