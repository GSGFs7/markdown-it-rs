//! Plugin-supplied edits for documents.

use std::ops::Range;

use crate::document::data::NodeData;
use crate::document::{Document, NodeId, NodeValue, Text};

#[derive(Clone, Debug)]
enum TextReplacement {
    String(String),
    Char(char),
}

impl TextReplacement {
    fn len(&self) -> usize {
        match self {
            Self::String(value) => value.len(),
            Self::Char(value) => value.len_utf8(),
        }
    }

    fn push_to(&self, output: &mut smallstr::SmallStr) {
        match self {
            Self::String(value) => output.push_str(value),
            Self::Char(value) => output.push(*value),
        }
    }
}

#[derive(Clone, Debug)]
struct ReplaceText {
    node: NodeId,
    range: Range<usize>,
    replacement: TextReplacement,
    sequence: usize,
}

#[derive(Clone, Debug)]
enum AttributeChange {
    Set(String),
    Remove,
}

#[derive(Clone, Debug)]
struct EditAttribute {
    node: NodeId,
    name: String,
    change: AttributeChange,
}

#[derive(Clone, Debug)]
#[cfg(feature = "sourcemap")]
struct EditSourceMap {
    node: NodeId,
    source_map: Option<crate::common::sourcemap::SourcePos>,
}

#[derive(Debug)]
struct ReplaceValue {
    node: NodeId,
    value: NodeData,
}

#[derive(Debug, Default)]
struct NodePatchSet {
    values: Vec<ReplaceValue>,
    text: Vec<ReplaceText>,
    attributes: Vec<EditAttribute>,
    #[cfg(feature = "sourcemap")]
    source_maps: Vec<EditSourceMap>,
}

impl NodePatchSet {
    fn len(&self) -> usize {
        let len = self.values.len() + self.text.len() + self.attributes.len();
        #[cfg(feature = "sourcemap")]
        let len = len + self.source_maps.len();
        len
    }

    fn is_empty(&self) -> bool {
        let empty = self.values.is_empty() && self.text.is_empty() && self.attributes.is_empty();
        #[cfg(feature = "sourcemap")]
        let empty = empty && self.source_maps.is_empty();
        empty
    }
}

/// A batch of content edits supplied by a plugin.
///
/// Structural changes go through [`Document`] immediately. Text ranges refer to
/// the text before commit, and targets must stay valid until then.
#[derive(Debug, Default)]
pub struct EditBatch {
    node_patches: NodePatchSet,
}

impl EditBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.node_patches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.node_patches.is_empty()
    }

    /// Replace a node's payload, preserving its ID, children, metadata, and existing source map.
    pub fn replace_value<T: NodeValue>(&mut self, node: NodeId, value: T) {
        self.node_patches.values.push(ReplaceValue {
            node,
            value: NodeData::new(value),
        });
    }

    /// Replace one byte range in a built-in `Text` node, preserving its metadata and source map.
    pub fn replace_text(
        &mut self,
        node: NodeId,
        range: Range<usize>,
        replacement: impl Into<String>,
    ) {
        self.push(node, range, TextReplacement::String(replacement.into()));
    }

    /// Replace one byte range with a single `char` without allocating (same metadata behavior as [`EditBatch::replace_text`]).
    pub fn replace_char(&mut self, node: NodeId, range: Range<usize>, replacement: char) {
        self.push(node, range, TextReplacement::Char(replacement));
    }

    /// Set an attribute, replacing every existing value with the same exact
    /// name with one value.
    pub fn set_attribute(
        &mut self,
        node: NodeId,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        self.node_patches.attributes.push(EditAttribute {
            node,
            name: name.into(),
            change: AttributeChange::Set(value.into()),
        });
    }

    /// Remove every attribute with the same exact name.
    pub fn remove_attribute(&mut self, node: NodeId, name: impl Into<String>) {
        self.node_patches.attributes.push(EditAttribute {
            node,
            name: name.into(),
            change: AttributeChange::Remove,
        });
    }

    /// Set or clear a node's best-effort source mapping.
    ///
    /// Validates `start <= end <= document.source_len()`, not UTF-8 boundaries or payload consistency.
    #[cfg(feature = "sourcemap")]
    pub fn set_source_map(
        &mut self,
        node: NodeId,
        source_map: Option<crate::common::sourcemap::SourcePos>,
    ) {
        self.node_patches
            .source_maps
            .push(EditSourceMap { node, source_map });
    }

    /// Apply a batch of edits supplied by a plugin.
    ///
    /// # Panics
    ///
    /// With debug assertions enabled, invalid batches panic before application.
    /// Otherwise, invalid batches may panic after partial changes; no rollback
    /// is guaranteed.
    #[track_caller]
    pub fn commit(mut self, document: &mut Document) {
        if self.is_empty() {
            return;
        }

        self.normalize();

        #[cfg(debug_assertions)]
        if let Err(error) = self.validate(document) {
            panic!("invalid edit batch: {error}");
        }

        self.apply_text(document);
        for edit in self.node_patches.values.drain(..) {
            document.replace_node_data(edit.node, edit.value);
        }
        #[cfg(feature = "sourcemap")]
        self.apply_source_maps(document);
        self.apply_attributes(document);
    }

    fn push(&mut self, node: NodeId, range: Range<usize>, replacement: TextReplacement) {
        self.node_patches.text.push(ReplaceText {
            node,
            range,
            replacement,
            sequence: self.node_patches.text.len(),
        });
    }

    fn normalize(&mut self) {
        self.sort_text_edits();
        self.sort_attribute_edits();
        #[cfg(feature = "sourcemap")]
        self.sort_source_map_edits();
    }

    fn sort_text_edits(&mut self) {
        self.node_patches.text.sort_unstable_by_key(|edit| {
            (
                edit.node.slot(),
                edit.node.generation(),
                edit.range.start,
                edit.range.end,
                edit.sequence,
            )
        });
    }

    fn sort_attribute_edits(&mut self) {
        self.node_patches
            .attributes
            .sort_unstable_by(|left, right| {
                (left.node.slot(), left.node.generation(), &left.name).cmp(&(
                    right.node.slot(),
                    right.node.generation(),
                    &right.name,
                ))
            });
    }

    #[cfg(feature = "sourcemap")]
    fn sort_source_map_edits(&mut self) {
        self.node_patches
            .source_maps
            .sort_unstable_by_key(|edit| (edit.node.slot(), edit.node.generation()));
    }

    fn apply_text(&self, document: &mut Document) {
        for edits in text_groups(&self.node_patches.text) {
            let node_id = edits[0].node;
            let text = document
                .value_mut::<Text>(node_id)
                .expect("text edit target must be a Text node")
                .content_mut();

            if let [edit] = edits {
                match &edit.replacement {
                    TextReplacement::String(replacement) => {
                        text.replace_range(edit.range.clone(), replacement.as_str());
                    }
                    TextReplacement::Char(replacement) => {
                        let mut encoded = [0; 4];
                        text.replace_range(
                            edit.range.clone(),
                            replacement.encode_utf8(&mut encoded),
                        );
                    }
                }
                continue;
            }

            let capacity = edits.iter().fold(text.len(), |len, edit| {
                len - (edit.range.end - edit.range.start) + edit.replacement.len()
            });
            let mut content = smallstr::SmallStr::with_capacity(capacity);
            let mut copied_until = 0;
            for edit in edits {
                content.push_str(&text[copied_until..edit.range.start]);
                edit.replacement.push_to(&mut content);
                copied_until = edit.range.end;
            }
            content.push_str(&text[copied_until..]);
            *text = content;
        }
    }

    fn apply_attributes(&mut self, document: &mut Document) {
        for edit in self.node_patches.attributes.drain(..) {
            match edit.change {
                AttributeChange::Set(value) => {
                    let attrs = document.node_mut_untracked(edit.node).attrs_mut();
                    if let Some(index) = attrs.iter().position(|attr| attr.0 == edit.name) {
                        attrs[index].1 = value;
                        let mut kept = false;
                        attrs.retain(|attr| {
                            if attr.0 == edit.name {
                                let keep = !kept;
                                kept = true;
                                keep
                            } else {
                                true
                            }
                        });
                    } else {
                        attrs.push((edit.name, value));
                    }
                }
                AttributeChange::Remove => {
                    if let Some(attrs) = document
                        .node_mut_untracked(edit.node)
                        .data
                        .attrs
                        .as_deref_mut()
                    {
                        attrs.retain(|attr| attr.0 != edit.name);
                    }
                }
            }
        }
    }

    #[cfg(feature = "sourcemap")]
    fn apply_source_maps(&mut self, document: &mut Document) {
        for edit in self.node_patches.source_maps.drain(..) {
            document
                .node_mut_untracked(edit.node)
                .set_srcmap(edit.source_map);
        }
    }
}

fn text_groups(edits: &[ReplaceText]) -> impl Iterator<Item = &[ReplaceText]> {
    let mut remaining = edits;
    std::iter::from_fn(move || {
        let first = remaining.first()?;
        let end = remaining
            .iter()
            .position(|edit| edit.node != first.node)
            .unwrap_or(remaining.len());
        let (group, rest) = remaining.split_at(end);
        remaining = rest;
        Some(group)
    })
}

#[cfg(test)]
mod tests;

#[cfg(debug_assertions)]
mod validation;
