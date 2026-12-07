use crate::MarkdownIt;
use crate::common::extset::RootExtSet;
use crate::document::{Document, NodeId, Root};
use crate::parser::inline::helpers::emph_pair::{EmphasisCleanup, fragments_join_children};

/// Shared state passed to core rules.
pub struct CoreState<'a> {
    /// Source after input normalization.
    pub(crate) source: &'a str,
    /// Parser configuration and rules.
    pub(crate) md: &'a MarkdownIt,
    /// Document built by the preceding rules (source-map rules resolve against [`Self::source`]).
    pub document: &'a mut Document,
}

impl<'a> CoreState<'a> {
    pub(crate) fn new(source: &'a str, md: &'a MarkdownIt, document: &'a mut Document) -> Self {
        Self {
            source,
            md,
            document,
        }
    }

    /// Normalized Markdown source for this parse.
    pub fn source(&self) -> &'a str {
        self.source
    }

    /// Parser instance that owns this core rule.
    pub fn markdown_it(&self) -> &'a MarkdownIt {
        self.md
    }

    /// Cross-block storage shared with inline parsing.
    pub fn root_ext_mut(&mut self) -> &mut RootExtSet {
        &mut self
            .document
            .node_mut(self.document.root())
            .cast_mut::<Root>()
            .expect("core parsing requires a Root payload")
            .ext
    }

    /// Run a transformation with mutable access to the document and root extensions.
    ///
    /// The extensions are moved out of `Root.ext` during the callback and restored afterward.
    pub fn with_root_ext<R>(&mut self, run: impl FnOnce(&mut Document, &mut RootExtSet) -> R) -> R {
        let ext = std::mem::take(self.root_ext_mut());
        let mut guard = RootExtGuard {
            document: self.document,
            ext,
        };
        run(guard.document, &mut guard.ext)
    }

    /// Parse `src` using the active inline rule chain and shared document
    /// extensions, returning detached inline nodes allocated in [`Self::document`].
    ///
    /// NUL bytes in `src` are normalized to U+FFFD. Because `src` does not
    /// share byte coordinates with the outer document source, the returned nodes
    /// have no source maps. Adjacent/empty `Text` fragments are normalized when
    /// emphasis cleanup is active.
    pub fn parse_inline(&mut self, src: &str) -> Vec<NodeId> {
        let md = self.md;
        let ruleset = md.inline.rules();
        let normalized = crate::markdown_it::normalize_input(src);
        let (content, _) = crate::markdown_it::normalize_inline_line_endings(normalized.as_ref());
        let cleanup = md.has_rule::<EmphasisCleanup>();
        self.with_root_ext(|document, root_ext| {
            let mut nodes = crate::parser::inline::InlineState::parse(
                document,
                content,
                Default::default(),
                md,
                ruleset,
                Some(root_ext),
            )
            .into_vec();
            if cleanup {
                fragments_join_children(document, &mut nodes);
            }
            nodes
        })
    }

    /// Parse `src` as inline content via [`Self::parse_inline`] and append the
    /// resulting nodes as children of `parent`.
    pub fn parse_inline_into(&mut self, parent: NodeId, src: &str) {
        let nodes = self.parse_inline(src);
        for node in nodes {
            self.document.push_child(parent, node);
        }
    }
}

struct RootExtGuard<'a> {
    document: &'a mut Document,
    ext: RootExtSet,
}

impl Drop for RootExtGuard<'_> {
    fn drop(&mut self) {
        if let Some(root) = self
            .document
            .node_mut(self.document.root())
            .cast_mut::<Root>()
        {
            root.ext = std::mem::take(&mut self.ext);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_shared_state_is_restored_when_a_transformation_unwinds() {
        let md = MarkdownIt::empty();
        let mut document = Document::new(Root::new());
        let mut state = CoreState::new("", &md, &mut document);
        state.root_ext_mut().insert(vec![1_u8]);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            state.with_root_ext(|document, ext| {
                assert!(
                    document
                        .node(document.root())
                        .cast::<Root>()
                        .unwrap()
                        .ext
                        .is_empty()
                );
                ext.get_mut::<Vec<u8>>().unwrap().push(2);
                panic!("interrupted transformation");
            });
        }));
        assert!(result.is_err());
        assert_eq!(state.root_ext_mut().get::<Vec<u8>>().unwrap(), &[1, 2]);
    }
}
