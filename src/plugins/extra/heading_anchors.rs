//! Add id attribute (slug) to headings.
//!
//! ```rust
//! let md = &mut markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(md);
//! markdown_it::plugins::extra::heading_anchors::add(md);
//!
//! assert_eq!(
//!     md.render("## An example heading"),
//!     "<h2 id=\"an-example-heading\">An example heading</h2>\n",
//! );
//! ```
use std::collections::{HashMap, HashSet};

use crate::MarkdownIt;
use crate::document::edit::EditBatch;
use crate::document::{Document, Node, Text, TextSpecial};
use crate::parser::core::{CoreRule, CoreState};
use crate::plugins::cmark::block::heading::ATXHeading;
use crate::plugins::cmark::block::lheading::SetextHeader;
use crate::plugins::cmark::inline::newline::Softbreak;

// --- pub method ---

/// Register heading anchors with [`HeadingAnchorsOptions::default`].
pub fn add(md: &mut MarkdownIt) {
    add_with_options(md, HeadingAnchorsOptions::default());
}

/// Register heading anchors with per-parser configuration.
pub fn add_with_options(md: &mut MarkdownIt, options: HeadingAnchorsOptions) {
    md.add_rule_instance(HeadingAnchorsRule::new(options))
        .after_named("inline")
        .after_named("footnote_tail");
}

// --- config ---

/// Algorithm used to turn heading text into an HTML `id` slug.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub enum SlugStrategy {
    /// Replace runs of non-alphanumeric characters with a single `-` (see [`simple_slugify_fn`]).
    #[default]
    Simple,
    /// GitHub-compatible heading slug rules (see [`github_slugify_fn`]).
    GitHub,
    /// User-supplied slug generator.
    Custom(fn(&str) -> String),
}

impl SlugStrategy {
    fn slugify(self, text: &str) -> String {
        match self {
            Self::Simple => simple_slugify_fn(text),
            Self::GitHub => github_slugify_fn(text),
            Self::Custom(slugify) => slugify(text),
        }
    }
}

/// How to handle headings that already carry an `id` attribute.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub enum ExistingIdPolicy {
    /// Keep the existing `id` and reserve it against collisions.
    #[default]
    Keep,
    /// Replace the existing `id` with a freshly generated slug.
    Override,
}

/// How to handle headings whose text produces an empty slug (e.g. `# !!!`).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum EmptySlugPolicy {
    /// Omit the `id` attribute (removing any existing `id` when overriding).
    #[default]
    Skip,
    /// Fall back to the given base string (e.g. `"section"`).
    Use(String),
}

/// Configuration for [`add_with_options`] and [`HeadingAnchorsRule`].
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct HeadingAnchorsOptions {
    /// Slug generation algorithm (default: [`SlugStrategy::Simple`]).
    pub strategy: SlugStrategy,
    /// Behavior when a heading already has an `id` (default: [`ExistingIdPolicy::Keep`]).
    pub existing_id: ExistingIdPolicy,
    /// Behavior when slugification produces an empty string (default: [`EmptySlugPolicy::Skip`]).
    pub empty_slug: EmptySlugPolicy,
    /// Optional prefix prepended to generated slugs (e.g. `"doc-"` -> `id="doc-hello"`).
    pub prefix: Option<String>,
}

impl HeadingAnchorsOptions {
    /// Create default heading anchor options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the slug generation strategy.
    pub fn with_strategy(mut self, strategy: SlugStrategy) -> Self {
        self.strategy = strategy;
        self
    }

    /// Set how existing heading `id` attributes are handled.
    pub fn with_existing_id(mut self, existing_id: ExistingIdPolicy) -> Self {
        self.existing_id = existing_id;
        self
    }

    /// Set how empty generated slugs are handled.
    pub fn with_empty_slug(mut self, empty_slug: EmptySlugPolicy) -> Self {
        self.empty_slug = empty_slug;
        self
    }

    /// Set an optional prefix prepended to generated slugs.
    pub fn with_prefix(mut self, prefix: impl Into<Option<String>>) -> Self {
        self.prefix = prefix.into();
        self
    }
}

// --- slugify function ---

/// Convert every run of non-alphanumeric characters to a single hyphen.
pub fn simple_slugify_fn(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut last_was_hyphen = true;

    for c in s.chars() {
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                result.push(lower);
            }
            last_was_hyphen = false;
        } else if !last_was_hyphen {
            result.push('-');
            last_was_hyphen = true;
        }
    }

    if last_was_hyphen && !result.is_empty() {
        result.pop();
    }

    result
}

/// Generate slugs using GitHub-style heading rules.
///
/// Most punctuation, symbols, and control characters are removed. ASCII
/// spaces become hyphens, while existing hyphens and connector punctuation
/// such as underscores are preserved.
pub fn github_slugify_fn(s: &str) -> String {
    use unicode_general_category::GeneralCategory::*;
    use unicode_general_category::get_general_category;

    let mut result = String::with_capacity(s.len());

    for c in s.chars() {
        if c == ' ' {
            result.push('-');
        } else if c == '-'
            || c.is_alphabetic()
            || matches!(
                get_general_category(c),
                UppercaseLetter
                    | LowercaseLetter
                    | TitlecaseLetter
                    | ModifierLetter
                    | OtherLetter
                    | NonspacingMark
                    | SpacingMark
                    | EnclosingMark
                    | DecimalNumber
                    | LetterNumber
                    | ConnectorPunctuation
            )
        {
            // UTF-8 may has many bytes
            result.extend(c.to_lowercase());
        }
    }

    result
}

/// Return whether `node` is an ATX or Setext heading.
pub fn is_heading(node: &Node) -> bool {
    node.is::<ATXHeading>() || node.is::<SetextHeader>()
}

/// Deduplicate `slug` against `used_ids` by appending `-1`, `-2`, ... as needed.
pub fn unique_slug(
    slug: String,
    used_ids: &mut HashSet<String>,
    next_suffix: &mut HashMap<String, usize>,
) -> String {
    if used_ids.insert(slug.clone()) {
        return slug;
    }

    // get the usize
    let suffix = next_suffix.entry(slug.clone()).or_insert(1);
    loop {
        let candidate = format!("{slug}-{suffix}");
        *suffix += 1;
        if used_ids.insert(candidate.clone()) {
            return candidate;
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum HeadingIdEdit {
    Keep,
    Remove,
    Set(String),
}

struct HeadingAnchorState<'a> {
    options: &'a HeadingAnchorsOptions,
    used_ids: HashSet<String>,
    next_suffix: HashMap<String, usize>,
}

impl<'a> HeadingAnchorState<'a> {
    fn new(options: &'a HeadingAnchorsOptions) -> Self {
        Self {
            options,
            used_ids: HashSet::new(),
            next_suffix: HashMap::new(),
        }
    }

    // Reserve IDs already assigned by earlier rules. IDs on headings are
    // excluded when they are going to be overridden.
    fn reserve_ids<'b>(
        &mut self,
        is_heading: bool,
        attrs: impl IntoIterator<Item = &'b (String, String)>,
    ) {
        if is_heading && matches!(self.options.existing_id, ExistingIdPolicy::Override) {
            return;
        }
        self.used_ids.extend(
            attrs
                .into_iter()
                .filter(|(name, _)| name == "id")
                .map(|(_, value)| value.clone()),
        );
    }

    fn edit_for_heading(&mut self, has_id: bool, text: &str) -> HeadingIdEdit {
        if has_id && matches!(self.options.existing_id, ExistingIdPolicy::Keep) {
            return HeadingIdEdit::Keep;
        }

        let mut slug = self.options.strategy.slugify(text);
        if slug.is_empty() {
            match &self.options.empty_slug {
                EmptySlugPolicy::Skip => {
                    return if has_id {
                        HeadingIdEdit::Remove
                    } else {
                        HeadingIdEdit::Keep
                    };
                }
                EmptySlugPolicy::Use(fallback) => slug.clone_from(fallback),
            }
        }
        if slug.is_empty() {
            // if fallback is also empty
            return if has_id {
                HeadingIdEdit::Remove
            } else {
                HeadingIdEdit::Keep
            };
        }
        if let Some(prefix) = &self.options.prefix {
            slug.insert_str(0, prefix);
        }

        HeadingIdEdit::Set(unique_slug(slug, &mut self.used_ids, &mut self.next_suffix))
    }
}

// --- rule ---

/// Heading anchors with owned runtime configuration.
#[derive(Debug, Default)]
pub struct HeadingAnchorsRule {
    options: HeadingAnchorsOptions,
}

impl HeadingAnchorsRule {
    /// Create a heading-anchor rule with the given `options`.
    pub fn new(options: HeadingAnchorsOptions) -> Self {
        Self { options }
    }

    /// Borrow the rule's configuration.
    pub fn options(&self) -> &HeadingAnchorsOptions {
        &self.options
    }

    /// Apply this rule's heading anchor options to a document in place.
    pub fn process(&self, document: &mut Document) {
        let edits = edits(document, &self.options);
        edits.commit(document);
    }
}

impl CoreRule for HeadingAnchorsRule {
    const NAMES: &'static [&'static str] = &["extra::heading_anchors"];

    fn run(&self, state: &mut CoreState<'_>) {
        self.process(state.document);
    }
}

fn edits(document: &Document, options: &HeadingAnchorsOptions) -> EditBatch {
    let mut state = HeadingAnchorState::new(options);
    let mut headings = Vec::new();
    let mut active_headings = Vec::new();
    for (node, depth) in document.subtree_with_depth(document.root()) {
        while active_headings
            .last()
            .is_some_and(|&(level, _)| level >= depth)
        {
            active_headings.pop();
        }
        let heading = is_heading(node);
        state.reserve_ids(heading, node.attrs());
        if heading {
            if !node.children().is_empty() {
                active_headings.push((depth, headings.len()));
            }
            headings.push(Heading::new(node));
        } else {
            append_text(node, &active_headings, &mut headings);
        }
    }

    let mut edits = EditBatch::new();
    for heading in headings {
        match state.edit_for_heading(heading.has_id, &heading.text) {
            HeadingIdEdit::Keep => {}
            HeadingIdEdit::Remove => edits.remove_attribute(heading.id, "id"),
            HeadingIdEdit::Set(slug) => edits.set_attribute(heading.id, "id", slug),
        }
    }
    edits
}

struct Heading {
    id: crate::document::NodeId,
    has_id: bool,
    text: String,
}

impl Heading {
    fn new(node: &Node) -> Self {
        Self {
            id: node.id(),
            has_id: node.attrs().iter().any(|(name, _)| name == "id"),
            text: String::new(),
        }
    }
}

fn append_text(node: &Node, active_headings: &[(usize, usize)], headings: &mut [Heading]) {
    let content = if let Some(text) = node.cast::<Text>() {
        Some(text.as_str())
    } else if let Some(text) = node.cast::<TextSpecial>() {
        Some(text.content())
    } else if node.is::<Softbreak>() {
        Some("\n")
    } else {
        None
    };
    if let Some(content) = content {
        for &(_, heading) in active_headings {
            headings[heading].text.push_str(content);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::core::{CoreRule, CoreState};
    use crate::parser::inline::InlineParserRule;

    #[derive(Default)]
    struct AddExistingHeadingId;
    impl CoreRule for AddExistingHeadingId {
        fn run(&self, state: &mut CoreState<'_>) {
            let root = &mut *state.document;
            let mut stack = vec![root.root()];
            while let Some(node) = stack.pop() {
                if (root.node(node).is::<ATXHeading>() || root.node(node).is::<SetextHeader>())
                    && root.children(node).iter().any(|&child| {
                        root.node(child)
                            .cast::<Text>()
                            .is_some_and(|text| text.as_str() == "Existing")
                    })
                {
                    root.node_mut(node)
                        .attrs_mut()
                        .push(("id".into(), "generated".into()));
                }
                stack.extend_from_slice(root.children(node));
            }
        }
    }

    fn parser(add_existing_id: bool) -> MarkdownIt {
        let mut md = MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        if add_existing_id {
            md.add_rule::<AddExistingHeadingId>()
                .after::<InlineParserRule>();
        }
        md
    }

    #[test]
    fn test_simple_slugify() {
        assert_eq!(simple_slugify_fn("Hello World!"), "hello-world");
        assert_eq!(simple_slugify_fn("Multiple   Spaces"), "multiple-spaces");
        assert_eq!(simple_slugify_fn("Äpfel"), "äpfel");
        assert_eq!(
            simple_slugify_fn("  leading and trailing  "),
            "leading-and-trailing"
        );
        assert_eq!(simple_slugify_fn("!!special--chars??"), "special-chars");
        assert_eq!(simple_slugify_fn("你好 world！"), "你好-world");
    }

    #[test]
    fn test_github_slugify() {
        assert_eq!(github_slugify_fn("Hello,  World!"), "hello--world");
        assert_eq!(
            github_slugify_fn("under_score-and-hyphen"),
            "under_score-and-hyphen"
        );
        assert_eq!(github_slugify_fn("你好，world 💃"), "你好world-");
        assert_eq!(github_slugify_fn("a\tb\u{a0}c"), "abc");
        assert_eq!(github_slugify_fn("a‿b ²"), "a‿b-");
    }

    #[test]
    fn test_atx_and_setext_heading_uniqueness() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        add(md);

        assert_eq!(
            md.render("# Test\n# Test\n\nTest\n===="),
            "<h1 id=\"test\">Test</h1>\n\
             <h1 id=\"test-1\">Test</h1>\n\
             <h1 id=\"test-2\">Test</h1>\n"
        );
    }

    #[test]
    fn test_uniqueness_handles_slug_suffix_collisions() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        add(md);

        assert_eq!(
            md.render("# Test\n# Test\n# Test\n# Test-1\n# Test-2\n# Test-1-1"),
            "<h1 id=\"test\">Test</h1>\n\
             <h1 id=\"test-1\">Test</h1>\n\
             <h1 id=\"test-2\">Test</h1>\n\
             <h1 id=\"test-1-1\">Test-1</h1>\n\
             <h1 id=\"test-2-1\">Test-2</h1>\n\
             <h1 id=\"test-1-1-1\">Test-1-1</h1>\n"
        );
    }

    #[test]
    fn test_empty_slug_fallback_and_prefix() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        add_with_options(
            md,
            HeadingAnchorsOptions {
                empty_slug: EmptySlugPolicy::Use("section".into()),
                prefix: Some("doc-".into()),
                ..HeadingAnchorsOptions::default()
            },
        );

        assert_eq!(
            md.render("# !!!\n# ???"),
            "<h1 id=\"doc-section\">!!!</h1>\n\
             <h1 id=\"doc-section-1\">???</h1>\n"
        );
    }

    #[test]
    fn test_empty_slug_is_skipped_by_default() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        add(md);

        assert_eq!(md.render("# !!!"), "<h1>!!!</h1>\n");
    }

    #[test]
    fn test_custom_slug_strategy_and_special_text() {
        fn custom(text: &str) -> String {
            format!("custom-{}", text.to_lowercase())
        }

        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        add_with_options(
            md,
            HeadingAnchorsOptions {
                strategy: SlugStrategy::Custom(custom),
                ..HeadingAnchorsOptions::default()
            },
        );

        assert_eq!(
            md.render("# A&amp;B"),
            "<h1 id=\"custom-a&amp;b\">A&amp;B</h1>\n"
        );
    }

    #[test]
    fn test_existing_id_is_kept_and_reserved() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        md.add_rule::<AddExistingHeadingId>()
            .after::<InlineParserRule>();
        add(md);

        assert_eq!(
            md.render("# Generated\n# Existing"),
            "<h1 id=\"generated-1\">Generated</h1>\n\
             <h1 id=\"generated\">Existing</h1>\n"
        );
    }

    #[test]
    fn test_existing_id_is_overridden() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        md.add_rule::<AddExistingHeadingId>()
            .after::<InlineParserRule>();
        add_with_options(
            md,
            HeadingAnchorsOptions {
                existing_id: ExistingIdPolicy::Override,
                ..HeadingAnchorsOptions::default()
            },
        );

        assert_eq!(
            md.render("# Existing"),
            "<h1 id=\"existing\">Existing</h1>\n"
        );
    }

    #[test]
    fn transform_matches_expected_output_options_and_text_semantics() {
        fn custom(text: &str) -> String {
            format!("custom-{}", text.to_lowercase())
        }

        let cases = [
            (
                "# Test\n# Test\n\nTest\n====\n# Test-1",
                HeadingAnchorsOptions::default(),
                false,
                "<h1 id=\"test\">Test</h1>\n<h1 id=\"test-1\">Test</h1>\n<h1 id=\"test-2\">Test</h1>\n<h1 id=\"test-1-1\">Test-1</h1>\n",
            ),
            (
                "# !!!\n# ???",
                HeadingAnchorsOptions {
                    empty_slug: EmptySlugPolicy::Use("section".into()),
                    prefix: Some("doc-".into()),
                    ..HeadingAnchorsOptions::default()
                },
                false,
                "<h1 id=\"doc-section\">!!!</h1>\n<h1 id=\"doc-section-1\">???</h1>\n",
            ),
            (
                "# !!!",
                HeadingAnchorsOptions::default(),
                false,
                "<h1>!!!</h1>\n",
            ),
            (
                "# A&amp;B",
                HeadingAnchorsOptions {
                    strategy: SlugStrategy::Custom(custom),
                    ..HeadingAnchorsOptions::default()
                },
                false,
                "<h1 id=\"custom-a&amp;b\">A&amp;B</h1>\n",
            ),
            (
                "A&amp;B\ncontinued\n---",
                HeadingAnchorsOptions::default(),
                false,
                "<h2 id=\"a-b-continued\">A&amp;B\ncontinued</h2>\n",
            ),
            (
                "# Generated\n# Existing",
                HeadingAnchorsOptions::default(),
                true,
                "<h1 id=\"generated-1\">Generated</h1>\n<h1 id=\"generated\">Existing</h1>\n",
            ),
            (
                "# Existing",
                HeadingAnchorsOptions {
                    existing_id: ExistingIdPolicy::Override,
                    ..HeadingAnchorsOptions::default()
                },
                true,
                "<h1 id=\"existing\">Existing</h1>\n",
            ),
        ];

        // Expected HTML captured from the pre-migration legacy parser.
        for (input, options, add_existing_id, expected) in cases {
            let mut md = parser(add_existing_id);
            add_with_options(&mut md, options);
            assert_eq!(md.render(input), expected, "{input:?}");
        }
    }

    #[test]
    fn configuration_is_isolated_per_parser() {
        let mut first = parser(false);
        add_with_options(
            &mut first,
            HeadingAnchorsOptions {
                prefix: Some("first-".into()),
                ..HeadingAnchorsOptions::default()
            },
        );
        let mut second = parser(false);
        add_with_options(
            &mut second,
            HeadingAnchorsOptions {
                prefix: Some("second-".into()),
                ..HeadingAnchorsOptions::default()
            },
        );
        let first_document = first.parse("# Heading");
        let second_document = second.parse("# Heading");

        assert_eq!(
            first.render_document(&first_document, "html"),
            "<h1 id=\"first-heading\">Heading</h1>\n"
        );
        assert_eq!(
            second.render_document(&second_document, "html"),
            "<h1 id=\"second-heading\">Heading</h1>\n"
        );
    }

    #[test]
    fn registration_populates_core_rules() {
        let mut md = MarkdownIt::empty();
        add(&mut md);

        assert!(md.has_rule::<HeadingAnchorsRule>());
    }
}
