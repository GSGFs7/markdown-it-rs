//! Post-inline `.rst` document transformations.

pub mod contents;
pub mod directives;
pub mod references;
pub mod sections;
pub mod substitutions;

use markdown_it::MarkdownIt;

/// Register `.rst` core post-processing rules.
pub fn add(md: &mut MarkdownIt) {
    sections::add(md);
    substitutions::add(md);
    directives::add(md);
    references::add(md);
    contents::add(md);
}
