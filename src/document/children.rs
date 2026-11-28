use std::ops::{Deref, DerefMut};

use super::NodeId;

/// Compact child list (24 B, same as `Vec<NodeId>`): 88%-96% of AST nodes have
/// <= 1 child, so inlining 0/1 entries avoids most per-node and temporary `Vec`
/// allocations across `Node`, `InlineState`, and `resolve_pending_inline`.
#[derive(Debug, Default)]
pub(crate) enum NodeChildren {
    #[default]
    Empty,
    One([NodeId; 1]),
    Many(Vec<NodeId>),
}

impl NodeChildren {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self::Empty
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[NodeId] {
        match self {
            Self::Empty => &[],
            Self::One(one) => one,
            Self::Many(many) => many,
        }
    }

    #[inline]
    pub(crate) fn as_mut_slice(&mut self) -> &mut [NodeId] {
        match self {
            Self::Empty => &mut [],
            Self::One(one) => one,
            Self::Many(many) => many,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_) => 1,
            Self::Many(many) => many.len(),
        }
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub(crate) fn push(&mut self, id: NodeId) {
        match self {
            Self::Empty => *self = Self::One([id]),
            Self::One([first]) => {
                // Match Vec's initial 4-element allocation for 8-byte NodeIds
                // so 3-child containers avoid an immediate 2 -> 4 realloc.
                let mut vec = Vec::with_capacity(4);
                vec.push(*first);
                vec.push(id);
                *self = Self::Many(vec);
            }
            Self::Many(many) => many.push(id),
        }
    }

    #[inline]
    pub(crate) fn pop(&mut self) -> Option<NodeId> {
        match self {
            Self::Empty => None,
            Self::One([id]) => {
                let id = *id;
                *self = Self::Empty;
                Some(id)
            }
            Self::Many(many) => many.pop(),
        }
    }

    pub(crate) fn insert(&mut self, index: usize, id: NodeId) {
        match self {
            Self::Empty => {
                assert_eq!(
                    index, 0,
                    "insertion index (is {index}) should be <= len (is 0)"
                );
                *self = Self::One([id]);
            }
            Self::One([first]) => {
                assert!(
                    index <= 1,
                    "insertion index (is {index}) should be <= len (is 1)"
                );
                let mut vec = Vec::with_capacity(4);
                if index == 0 {
                    vec.push(id);
                    vec.push(*first);
                } else {
                    vec.push(*first);
                    vec.push(id);
                }
                *self = Self::Many(vec);
            }
            Self::Many(many) => many.insert(index, id),
        }
    }

    pub(crate) fn remove(&mut self, index: usize) -> NodeId {
        match self {
            Self::Empty => panic!("removal index (is {index}) should be < len (is 0)"),
            Self::One([id]) => {
                assert_eq!(
                    index, 0,
                    "removal index (is {index}) should be < len (is 1)"
                );
                let id = *id;
                *self = Self::Empty;
                id
            }
            Self::Many(many) => many.remove(index),
        }
    }

    #[inline]
    pub(crate) fn split_off(&mut self, at: usize) -> Self {
        match self {
            Self::Empty => {
                assert_eq!(at, 0, "`at` split index (is {at}) should be <= len (is 0)");
                Self::Empty
            }
            Self::One([id]) => match at {
                0 => {
                    let id = *id;
                    *self = Self::Empty;
                    Self::One([id])
                }
                1 => Self::Empty,
                _ => panic!("`at` split index (is {at}) should be <= len (is 1)"),
            },
            Self::Many(many) => {
                assert!(
                    at <= many.len(),
                    "`at` split index (is {at}) should be <= len (is {})",
                    many.len()
                );
                match many.len() - at {
                    0 => Self::Empty,
                    1 => Self::One([many.pop().unwrap()]),
                    _ => Self::Many(many.split_off(at)),
                }
            }
        }
    }

    #[inline]
    pub(crate) fn from_vec(vec: Vec<NodeId>) -> Self {
        match vec.len() {
            0 => Self::Empty,
            1 => Self::One([vec[0]]),
            _ => Self::Many(vec),
        }
    }

    #[inline]
    pub(crate) fn into_vec(self) -> Vec<NodeId> {
        match self {
            Self::Empty => Vec::new(),
            Self::One([id]) => vec![id],
            Self::Many(many) => many,
        }
    }
}

impl Deref for NodeChildren {
    type Target = [NodeId];

    #[inline]
    fn deref(&self) -> &[NodeId] {
        self.as_slice()
    }
}

impl DerefMut for NodeChildren {
    #[inline]
    fn deref_mut(&mut self) -> &mut [NodeId] {
        self.as_mut_slice()
    }
}

impl From<Vec<NodeId>> for NodeChildren {
    #[inline]
    fn from(vec: Vec<NodeId>) -> Self {
        Self::from_vec(vec)
    }
}

#[cfg(test)]
mod tests {
    use std::mem::size_of;

    use super::*;

    fn id(slot: u32) -> NodeId {
        NodeId {
            slot,
            generation: 0,
        }
    }

    #[test]
    fn layout_matches_vec_size() {
        assert_eq!(size_of::<NodeChildren>(), size_of::<Vec<NodeId>>());
    }

    #[test]
    fn push_pop_insert_remove_preserve_order_and_capacity() {
        let mut children = NodeChildren::new();
        assert!(children.is_empty());

        children.push(id(1));
        assert!(matches!(children, NodeChildren::One(_)));
        assert_eq!(&*children, &[id(1)]);

        assert_eq!(children.pop(), Some(id(1)));
        assert!(matches!(children, NodeChildren::Empty));
        assert_eq!(children.pop(), None);

        children.insert(0, id(2));
        children.insert(0, id(1));
        children.insert(2, id(3));
        assert_eq!(&*children, &[id(1), id(2), id(3)]);

        assert_eq!(children.remove(1), id(2));
        assert_eq!(&*children, &[id(1), id(3)]);

        // Removing from Many keeps the backing Vec capacity instead of ping-ponging.
        assert_eq!(children.pop(), Some(id(3)));
        assert_eq!(children.pop(), Some(id(1)));
        assert!(matches!(children, NodeChildren::Many(ref v) if v.capacity() >= 4));
    }

    #[test]
    fn split_off_avoids_heap_allocation_for_empty_and_single_tail() {
        let mut children = NodeChildren::new();
        assert!(matches!(children.split_off(0), NodeChildren::Empty));

        children.push(id(10));
        assert!(matches!(children.split_off(1), NodeChildren::Empty));
        assert_eq!(&*children, &[id(10)]);
        let taken = children.split_off(0);
        assert!(matches!(taken, NodeChildren::One(_)));
        assert_eq!(&*taken, &[id(10)]);
        assert!(children.is_empty());

        for s in 0..4 {
            children.push(id(s));
        }
        let tail_one = children.split_off(3);
        assert!(matches!(tail_one, NodeChildren::One(_)));
        assert_eq!(&*tail_one, &[id(3)]);
        assert_eq!(&*children, &[id(0), id(1), id(2)]);

        let tail_two = children.split_off(1);
        assert!(matches!(tail_two, NodeChildren::Many(_)));
        assert_eq!(&*tail_two, &[id(1), id(2)]);
        assert_eq!(&*children, &[id(0)]);
    }

    #[test]
    fn from_vec_and_into_vec_round_trip() {
        assert!(matches!(
            NodeChildren::from_vec(vec![]),
            NodeChildren::Empty
        ));
        let one = NodeChildren::from_vec(vec![id(7)]);
        assert!(matches!(one, NodeChildren::One(_)));
        assert_eq!(one.into_vec(), vec![id(7)]);

        let many = NodeChildren::from_vec(vec![id(1), id(2)]);
        assert!(matches!(many, NodeChildren::Many(_)));
        assert_eq!(many.into_vec(), vec![id(1), id(2)]);
    }
}
