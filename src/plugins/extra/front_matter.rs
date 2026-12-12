//! YAML (`---`) and TOML (`+++`) front matter at the start of a document.
//!
//! Parsed front matter emits no AST node and is stored in the document root's
//! extensions as [`FrontMatter`].
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it::document::Root;
//! use markdown_it::plugins::extra::front_matter::{self, FrontMatter, FrontMatterKind};
//!
//! let mut md = MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! front_matter::add(&mut md);
//!
//! let doc = md.parse("---\ntitle: Hello\n---\n\nBody");
//! let fm = doc.value::<Root>(doc.root()).unwrap().ext.get::<FrontMatter>().unwrap();
//! assert_eq!(fm.kind, FrontMatterKind::Yaml);
//! assert_eq!(fm.raw(), "title: Hello");
//! assert_eq!(md.render_document(&doc, "html"), "<p>Body</p>\n");
//! ```

use crate::MarkdownIt;
use crate::document::NodeId;
use crate::parser::block::{BlockRule, BlockState};

/// Default maximum number of document lines searched for the closing delimiter.
pub const DEFAULT_MAX_LINES: usize = 256;

/// Front-matter delimiter syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrontMatterKind {
    /// YAML front matter delimited by `---`.
    Yaml,
    /// TOML front matter delimited by `+++`.
    Toml,
}

/// Extracted front matter stored in [`Root::ext`](crate::document::Root::ext).
#[derive(Debug, Clone)]
pub struct FrontMatter {
    /// Detected front-matter syntax (`Yaml` or `Toml`).
    pub kind: FrontMatterKind,
    raw: String,
    /// Zero-based opening delimiter line index.
    pub start_line: usize,
    /// Zero-based closing delimiter line index.
    pub end_line: usize,
}

impl FrontMatter {
    /// Create a front-matter payload.
    pub fn new(
        kind: FrontMatterKind,
        raw: impl Into<String>,
        start_line: usize,
        end_line: usize,
    ) -> Self {
        Self {
            kind,
            raw: raw.into(),
            start_line,
            end_line,
        }
    }

    /// Borrow the raw front-matter text.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Replace the raw front-matter text.
    pub fn set_raw(&mut self, raw: impl Into<String>) {
        self.raw = raw.into();
    }

    /// Parse the raw front-matter text with a caller-supplied parser function.
    pub fn parse_with<T, E>(
        &self,
        parser: impl FnOnce(FrontMatterKind, &str) -> Result<T, E>,
    ) -> Result<T, E> {
        parser(self.kind, &self.raw)
    }
}

#[derive(Debug, Clone, Copy)]
struct FrontMatterSettings {
    max_lines: usize,
}

/// Block rule that extracts leading YAML/TOML front matter into root extensions.
pub struct FrontMatterScanner;

impl BlockRule for FrontMatterScanner {
    const MARKERS: &'static [char] = &['-', '+'];
    const NAMES: &'static [&'static str] = &["front_matter", "frontmatter"];

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (kind, end_line) = scan_front_matter(state.md, state.line, state.line_max, |line| {
            (state.get_line(line), state.line_indent(line))
        })?;
        let (raw, _) = state.get_lines(1, end_line, 0, false);
        state
            .root_ext
            .insert(FrontMatter::new(kind, raw, 0, end_line));
        // root extensions only, no rendered node
        Some((None, end_line + 1))
    }
}

fn scan_front_matter<'a>(
    md: &MarkdownIt,
    line: usize,
    line_max: usize,
    get_line: impl Fn(usize) -> (&'a str, i32),
) -> Option<(FrontMatterKind, usize)> {
    if line != 0 || get_line(0).1 != 0 {
        return None;
    }
    let (kind, closer) = match get_line(0).0.trim_end() {
        "---" => (FrontMatterKind::Yaml, "---"),
        "+++" => (FrontMatterKind::Toml, "+++"),
        _ => return None,
    };
    let max_lines = md
        .ext
        .get::<FrontMatterSettings>()
        .map(|settings| settings.max_lines)
        .unwrap_or(DEFAULT_MAX_LINES);
    let end_line = (1..line_max.min(max_lines)).find(|&line| {
        let (text, indent) = get_line(line);
        indent == 0 && text.trim_end() == closer
    })?;
    Some((kind, end_line))
}

/// Register the front-matter scanner with [`DEFAULT_MAX_LINES`].
pub fn add(md: &mut MarkdownIt) {
    add_with_max_lines(md, DEFAULT_MAX_LINES);
}

/// Register the front-matter scanner, scanning at most `max_lines` lines for the closing delimiter.
pub fn add_with_max_lines(md: &mut MarkdownIt, max_lines: usize) {
    md.ext.insert(FrontMatterSettings { max_lines });
    md.block.add_rule::<FrontMatterScanner>().before_all();
}

/// Update the maximum number of lines scanned for the closing front-matter delimiter.
pub fn set_max_lines(md: &mut MarkdownIt, max_lines: usize) {
    md.ext.insert(FrontMatterSettings { max_lines });
}

#[cfg(test)]
mod tests {
    use crate as markdown_it;

    #[test]
    fn front_matter_extracts_yaml_and_does_not_render() {
        use markdown_it::document::Root;
        use markdown_it::plugins::extra::front_matter::{FrontMatter, FrontMatterKind};

        let md = &mut markdown_it::MarkdownIt::empty();
        markdown_it::plugins::extra::front_matter::add(md);
        markdown_it::plugins::cmark::add(md);

        let ast = md.parse("---\ntitle: Hello\ntags:\n  - rust\n---\n# Post\n");
        let root = ast.node(ast.root()).cast::<Root>().unwrap();
        let front_matter = root.ext.get::<FrontMatter>().unwrap();

        assert_eq!(front_matter.kind, FrontMatterKind::Yaml);
        assert_eq!(front_matter.raw(), "title: Hello\ntags:\n  - rust");
        assert_eq!(front_matter.start_line, 0);
        assert_eq!(front_matter.end_line, 4);
        assert_eq!(md.render_document(&ast, "html"), "<h1>Post</h1>\n");
    }

    #[test]
    fn front_matter_extracts_toml() {
        use markdown_it::document::Root;
        use markdown_it::plugins::extra::front_matter::{FrontMatter, FrontMatterKind};

        let md = &mut markdown_it::MarkdownIt::empty();
        markdown_it::plugins::extra::front_matter::add(md);
        markdown_it::plugins::cmark::add(md);

        let ast = md.parse("+++\ntitle = \"Hello\"\n+++\nBody");
        let root = ast.node(ast.root()).cast::<Root>().unwrap();
        let front_matter = root.ext.get::<FrontMatter>().unwrap();

        assert_eq!(front_matter.kind, FrontMatterKind::Toml);
        assert_eq!(front_matter.raw(), "title = \"Hello\"");
        assert_eq!(md.render_document(&ast, "html"), "<p>Body</p>\n");
    }

    #[test]
    fn front_matter_can_be_parsed_by_user_callback() {
        use markdown_it::document::Root;
        use markdown_it::plugins::extra::front_matter::{FrontMatter, FrontMatterKind};

        #[derive(Debug, PartialEq, Eq)]
        struct Metadata {
            title: String,
        }

        let md = &mut markdown_it::MarkdownIt::empty();
        markdown_it::plugins::extra::front_matter::add(md);
        markdown_it::plugins::cmark::add(md);

        let ast = md.parse("---\ntitle: Hello\n---\nBody");
        let root = ast.node(ast.root()).cast::<Root>().unwrap();
        let front_matter = root.ext.get::<FrontMatter>().unwrap();

        let metadata = front_matter
            .parse_with(|kind, raw| match kind {
                FrontMatterKind::Yaml => raw
                    .strip_prefix("title: ")
                    .map(|title| Metadata {
                        title: title.to_owned(),
                    })
                    .ok_or("missing title"),
                FrontMatterKind::Toml => Err("unsupported front matter format"),
            })
            .unwrap();

        assert_eq!(
            metadata,
            Metadata {
                title: "Hello".to_owned(),
            }
        );
    }

    #[test]
    fn front_matter_respects_max_line_limit() {
        use markdown_it::document::Root;
        use markdown_it::plugins::extra::front_matter::FrontMatter;

        let md = &mut markdown_it::MarkdownIt::empty();
        markdown_it::plugins::extra::front_matter::add_with_max_lines(md, 3);
        markdown_it::plugins::cmark::add(md);

        let ast = md.parse("---\ntitle: Hello\nstill: metadata\n---\nBody");
        let root = ast.node(ast.root()).cast::<Root>().unwrap();

        assert!(root.ext.get::<FrontMatter>().is_none());
        assert_eq!(
            md.render_document(&ast, "html"),
            "<hr>\n<h2>title: Hello\nstill: metadata</h2>\n<p>Body</p>\n"
        );
    }
}
