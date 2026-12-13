use std::any::{Any, TypeId, type_name};

use downcast_rs::impl_downcast;

use super::cleanup::FragmentState;
use crate::common::extset::NodeExtSet;
use crate::document::{HtmlAttributes, NodeValue, Text};

static EMPTY_ATTRS: HtmlAttributes = Vec::new();

trait StoredNodeValue: NodeValue {
    fn type_name(&self) -> &'static str;
}

impl<T: NodeValue> StoredNodeValue for T {
    fn type_name(&self) -> &'static str {
        type_name::<T>()
    }
}

impl_downcast!(StoredNodeValue);

/// Payload storage inside `NodeData`.
///
/// `Text` accounts for 42%-62.5% of AST nodes and fits inside the 32 B
/// footprint already occupied by `(TypeId, Box<dyn StoredNodeValue>)`,
/// eliminating per-node `Box<Text>` heap allocations without growing `Node`.
/// Type names for cold debugging/errors are fetched through the vtable rather
/// than stored inline in every node.
#[derive(Debug)]
enum NodeStorage {
    Text(Text),
    Boxed(TypeId, Box<dyn StoredNodeValue>),
}

#[derive(Debug)]
pub(super) struct NodeData {
    #[cfg(feature = "sourcemap")]
    pub(super) srcmap: Option<crate::common::sourcemap::SourcePos>,
    pub(super) ext: NodeExtSet,
    pub(super) attrs: Option<Box<HtmlAttributes>>,
    pub(super) transparent: bool,
    pub(super) fragment_state: FragmentState,
    pub(super) cleanup_queued: bool,
    storage: NodeStorage,
}

impl NodeData {
    #[inline]
    pub(super) fn new<T: NodeValue>(value: T) -> Self {
        let (fragment_state, storage) = if TypeId::of::<T>() == TypeId::of::<Text>() {
            let mut slot = Some(value);
            let text = (&mut slot as &mut dyn Any)
                .downcast_mut::<Option<Text>>()
                .and_then(Option::take)
                .expect("checked Text TypeId");
            let state = if text.is_empty() {
                FragmentState::EmptyOrEditedText
            } else {
                FragmentState::NonEmptyText
            };
            (state, NodeStorage::Text(text))
        } else {
            (
                FragmentState::Other,
                NodeStorage::Boxed(TypeId::of::<T>(), Box::new(value)),
            )
        };
        Self {
            #[cfg(feature = "sourcemap")]
            srcmap: None,
            ext: NodeExtSet::new(),
            attrs: None,
            transparent: false,
            fragment_state,
            cleanup_queued: false,
            storage,
        }
    }

    #[inline]
    pub(super) fn attrs(&self) -> &HtmlAttributes {
        self.attrs.as_deref().unwrap_or(&EMPTY_ATTRS)
    }

    #[inline]
    pub(super) fn attrs_mut(&mut self) -> &mut HtmlAttributes {
        self.attrs.get_or_insert_with(Box::default)
    }

    #[inline]
    pub(super) fn is_text_kind(&self) -> bool {
        self.fragment_state.is_text_kind()
    }

    #[inline]
    pub(super) fn name(&self) -> &'static str {
        match &self.storage {
            NodeStorage::Text(_) => type_name::<Text>(),
            NodeStorage::Boxed(_, value) => value.as_ref().type_name(),
        }
    }

    #[inline]
    pub(super) fn as_text(&self) -> Option<&Text> {
        match &self.storage {
            NodeStorage::Text(text) => Some(text),
            NodeStorage::Boxed(..) => None,
        }
    }

    #[inline]
    pub(super) fn type_id(&self) -> TypeId {
        match &self.storage {
            NodeStorage::Text(_) => TypeId::of::<Text>(),
            NodeStorage::Boxed(type_id, _) => *type_id,
        }
    }

    #[inline]
    pub(super) fn is<T: NodeValue>(&self) -> bool {
        if TypeId::of::<T>() == TypeId::of::<Text>() {
            matches!(self.storage, NodeStorage::Text(_))
        } else {
            match &self.storage {
                NodeStorage::Text(_) => false,
                NodeStorage::Boxed(type_id, _) => *type_id == TypeId::of::<T>(),
            }
        }
    }

    #[inline]
    pub(super) fn cast<T: NodeValue>(&self) -> Option<&T> {
        if TypeId::of::<T>() == TypeId::of::<Text>() {
            match &self.storage {
                NodeStorage::Text(text) => (text as &dyn Any).downcast_ref::<T>(),
                NodeStorage::Boxed(..) => None,
            }
        } else {
            match &self.storage {
                NodeStorage::Text(_) => None,
                NodeStorage::Boxed(type_id, node_value) if *type_id == TypeId::of::<T>() => {
                    node_value.downcast_ref::<T>()
                }
                NodeStorage::Boxed(..) => None,
            }
        }
    }

    #[inline]
    pub(super) fn cast_mut<T: NodeValue>(&mut self) -> Option<&mut T> {
        if TypeId::of::<T>() == TypeId::of::<Text>() {
            match &mut self.storage {
                NodeStorage::Text(text) => {
                    self.fragment_state = FragmentState::EmptyOrEditedText;
                    (text as &mut dyn Any).downcast_mut::<T>()
                }
                NodeStorage::Boxed(..) => None,
            }
        } else {
            match &mut self.storage {
                NodeStorage::Text(_) => None,
                NodeStorage::Boxed(type_id, node_value) if *type_id == TypeId::of::<T>() => {
                    node_value.downcast_mut::<T>()
                }
                NodeStorage::Boxed(..) => None,
            }
        }
    }

    #[inline]
    pub(super) fn replace_value(&mut self, replacement: Self) {
        self.fragment_state = replacement.fragment_state;
        self.storage = replacement.storage;
    }
}

#[cfg(test)]
mod tests {
    use std::any::{TypeId, type_name};
    use std::mem::size_of;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Debug)]
    struct DropCounter(Arc<AtomicUsize>);

    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn inline_text_storage_does_not_grow_node_layout() {
        assert_eq!(
            size_of::<NodeStorage>(),
            size_of::<(TypeId, Box<dyn StoredNodeValue>)>()
        );
        #[cfg(all(target_pointer_width = "64", not(feature = "sourcemap")))]
        assert_eq!(size_of::<crate::document::Node>(), 96);
    }

    #[test]
    fn inline_text_preserves_type_identity_and_fragment_state() {
        let mut data = NodeData::new(Text::new("hello"));
        assert!(matches!(data.storage, NodeStorage::Text(_)));
        assert_eq!(data.type_id(), TypeId::of::<Text>());
        assert_eq!(data.name(), type_name::<Text>());
        assert!(data.is::<Text>());
        assert!(!data.is::<DropCounter>());
        assert!(data.is_text_kind());
        assert_eq!(data.fragment_state, FragmentState::NonEmptyText);
        assert_eq!(data.cast::<Text>().unwrap().as_str(), "hello");
        assert!(data.cast::<DropCounter>().is_none());

        data.cast_mut::<Text>().unwrap().set_content("world");
        assert_eq!(data.fragment_state, FragmentState::EmptyOrEditedText);
        assert_eq!(data.cast::<Text>().unwrap().as_str(), "world");

        let empty = NodeData::new(Text::new(""));
        assert_eq!(empty.fragment_state, FragmentState::EmptyOrEditedText);
    }

    #[test]
    fn replace_value_across_inline_and_boxed_drops_each_payload_once() {
        let drops = Arc::new(AtomicUsize::new(0));
        {
            let mut data = NodeData::new(DropCounter(Arc::clone(&drops)));
            data.attrs_mut().push(("id".into(), "kept".into()));
            assert!(data.is::<DropCounter>());
            assert!(!data.is::<Text>());
            assert!(data.cast::<Text>().is_none());

            // Boxed -> inline Text drops old boxed payload once and preserves metadata.
            data.replace_value(NodeData::new(Text::new("inline")));
            assert_eq!(drops.load(Ordering::Relaxed), 1);
            assert!(data.is::<Text>());
            assert_eq!(data.cast::<Text>().unwrap().as_str(), "inline");
            assert_eq!(data.attrs(), &vec![("id".into(), "kept".into())]);

            // Inline Text -> Boxed transitions cleanly.
            data.replace_value(NodeData::new(DropCounter(Arc::clone(&drops))));
            assert_eq!(drops.load(Ordering::Relaxed), 1);
            assert!(data.is::<DropCounter>());
            assert_eq!(data.fragment_state, FragmentState::Other);
        }
        assert_eq!(drops.load(Ordering::Relaxed), 2);
    }
}
