//! Extension sets
//!
//! These things allow you to put custom data inside internal markdown-it structures.
//!

use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::BuildHasherDefault;

use downcast_rs::{Downcast, impl_downcast};

use crate::common::TypeKey;
use crate::common::typekey::TypeIdHasher;

/// A value that can be stored in an extension set.
///
/// This trait is implemented automatically for every `Debug + Send + Sync + 'static` type.
pub trait Extension: Debug + Downcast + Send + Sync {}
impl<T: Debug + Downcast + Send + Sync> Extension for T {}
impl_downcast!(Extension);

type ExtMap = HashMap<TypeKey, Box<dyn Extension>, BuildHasherDefault<TypeIdHasher>>;

/// Session extension storage (`InlineRootExtSet`): sessions hold <= 2 entries
/// across measured corpora and live off-arena, so inlining 2 entries avoids
/// per-session `HashMap` allocations without growing `Node`.
#[derive(Default)]
enum SessionExtStorage {
    #[default]
    Empty,
    One(TypeKey, Box<dyn Extension>),
    Two([(TypeKey, Box<dyn Extension>); 2]),
    Map(Box<ExtMap>),
}

impl SessionExtStorage {
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(..) => 1,
            Self::Two(_) => 2,
            Self::Map(map) => map.len(),
        }
    }

    #[inline]
    fn clear(&mut self) {
        match self {
            Self::Empty => {}
            Self::One(..) | Self::Two(_) => *self = Self::Empty,
            Self::Map(map) => map.clear(),
        }
    }

    #[inline]
    fn contains<T: Extension>(&self) -> bool {
        let key = TypeKey::of::<T>();
        match self {
            Self::Empty => false,
            Self::One(k, _) => *k == key,
            Self::Two([e0, e1]) => e0.0 == key || e1.0 == key,
            Self::Map(map) => map.contains_key(&key),
        }
    }

    #[inline]
    fn get<T: Extension>(&self) -> Option<&T> {
        let key = TypeKey::of::<T>();
        match self {
            Self::Empty => None,
            Self::One(k, v) => (*k == key).then(|| v.downcast_ref::<T>()).flatten(),
            Self::Two([e0, e1]) => {
                if e0.0 == key {
                    e0.1.downcast_ref::<T>()
                } else if e1.0 == key {
                    e1.1.downcast_ref::<T>()
                } else {
                    None
                }
            }
            Self::Map(map) => map.get(&key)?.downcast_ref::<T>(),
        }
    }

    #[inline]
    fn get_mut<T: Extension>(&mut self) -> Option<&mut T> {
        let key = TypeKey::of::<T>();
        match self {
            Self::Empty => None,
            Self::One(k, v) => (*k == key).then(|| v.downcast_mut::<T>()).flatten(),
            Self::Two([e0, e1]) => {
                if e0.0 == key {
                    e0.1.downcast_mut::<T>()
                } else if e1.0 == key {
                    e1.1.downcast_mut::<T>()
                } else {
                    None
                }
            }
            Self::Map(map) => map.get_mut(&key)?.downcast_mut::<T>(),
        }
    }

    fn get_or_insert_with<T: Extension>(&mut self, f: impl FnOnce() -> T) -> &mut T {
        let key = TypeKey::of::<T>();
        match &*self {
            Self::One(k, _) if *k == key => {
                let Self::One(_, v) = self else {
                    unreachable!()
                };
                return v.downcast_mut::<T>().unwrap();
            }
            Self::Two([e0, e1]) if e0.0 == key || e1.0 == key => {
                let first = e0.0 == key;
                let Self::Two([e0, e1]) = self else {
                    unreachable!()
                };
                let target = if first { &mut e0.1 } else { &mut e1.1 };
                return target.downcast_mut::<T>().unwrap();
            }
            Self::Map(_) => {
                let Self::Map(map) = self else { unreachable!() };
                let result = map.entry(key).or_insert_with(|| Box::new(f()));
                return result.downcast_mut::<T>().unwrap();
            }
            _ => {}
        }

        // Evaluate `f` before mutating `self` so panics leave existing entries intact.
        let value: Box<dyn Extension> = Box::new(f());
        match std::mem::replace(self, Self::Empty) {
            Self::Empty => {
                *self = Self::One(key, value);
                let Self::One(_, v) = self else {
                    unreachable!()
                };
                v.downcast_mut::<T>().unwrap()
            }
            Self::One(k1, v1) => {
                *self = Self::Two([(k1, v1), (key, value)]);
                let Self::Two([_, e1]) = self else {
                    unreachable!()
                };
                e1.1.downcast_mut::<T>().unwrap()
            }
            Self::Two([e0, e1]) => {
                let mut map = Box::new(ExtMap::default());
                map.reserve(3);
                map.insert(e0.0, e0.1);
                map.insert(e1.0, e1.1);
                map.insert(key, value);
                *self = Self::Map(map);
                let Self::Map(map) = self else { unreachable!() };
                map.get_mut(&key).unwrap().downcast_mut::<T>().unwrap()
            }
            Self::Map(_) => unreachable!(),
        }
    }

    fn insert<T: Extension>(&mut self, value: T) -> Option<T> {
        let key = TypeKey::of::<T>();
        match self {
            Self::One(k, v) if *k == key => {
                let old = std::mem::replace(v, Box::new(value));
                return Some(*old.downcast::<T>().unwrap());
            }
            Self::Two([e0, e1]) if e0.0 == key || e1.0 == key => {
                let target = if e0.0 == key { &mut e0.1 } else { &mut e1.1 };
                let old = std::mem::replace(target, Box::new(value));
                return Some(*old.downcast::<T>().unwrap());
            }
            Self::Map(map) => {
                let old = map.insert(key, Box::new(value))?;
                return Some(*old.downcast::<T>().unwrap());
            }
            _ => {}
        }

        let boxed: Box<dyn Extension> = Box::new(value);
        match std::mem::replace(self, Self::Empty) {
            Self::Empty => {
                *self = Self::One(key, boxed);
            }
            Self::One(k1, v1) => {
                *self = Self::Two([(k1, v1), (key, boxed)]);
            }
            Self::Two([e0, e1]) => {
                let mut map = Box::new(ExtMap::default());
                map.reserve(3);
                map.insert(e0.0, e0.1);
                map.insert(e1.0, e1.1);
                map.insert(key, boxed);
                *self = Self::Map(map);
            }
            Self::Map(_) => unreachable!(),
        }
        None
    }

    fn remove<T: Extension>(&mut self) -> Option<T> {
        let key = TypeKey::of::<T>();
        match self {
            Self::Empty => None,
            Self::One(k, _) if *k == key => {
                let Self::One(_, v) = std::mem::replace(self, Self::Empty) else {
                    unreachable!()
                };
                Some(*v.downcast::<T>().unwrap())
            }
            Self::One(..) => None,
            Self::Two([e0, e1]) if e0.0 == key || e1.0 == key => {
                let Self::Two([e0, e1]) = std::mem::replace(self, Self::Empty) else {
                    unreachable!()
                };
                if e0.0 == key {
                    *self = Self::One(e1.0, e1.1);
                    Some(*e0.1.downcast::<T>().unwrap())
                } else {
                    *self = Self::One(e0.0, e0.1);
                    Some(*e1.1.downcast::<T>().unwrap())
                }
            }
            Self::Two(_) => None,
            Self::Map(map) => {
                let old = map.remove(&key)?;
                Some(*old.downcast::<T>().unwrap())
            }
        }
    }

    fn fmt_map(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut m = f.debug_map();
        match self {
            Self::Empty => {}
            Self::One(k, v) => {
                m.entry(k, v);
            }
            Self::Two([e0, e1]) => {
                m.entry(&e0.0, &e0.1);
                m.entry(&e1.0, &e1.1);
            }
            Self::Map(map) => {
                for (k, v) in map.iter() {
                    m.entry(k, v);
                }
            }
        }
        m.finish()
    }
}

/// Out-of-line node extension storage (8 B when empty): 99%+ of AST nodes have
/// no extensions (`max = 1` in measured corpora), so boxing shrinks `Node` by
/// 24 B and avoids a `HashMap` table for single-entry nodes.
enum NodeExtInner {
    One(TypeKey, Box<dyn Extension>),
    Map(ExtMap),
}

#[derive(Default)]
struct NodeExtSlimStorage(Option<Box<NodeExtInner>>);

impl NodeExtSlimStorage {
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn len(&self) -> usize {
        match self.0.as_deref() {
            None => 0,
            Some(NodeExtInner::One(..)) => 1,
            Some(NodeExtInner::Map(map)) => map.len(),
        }
    }

    #[inline]
    fn clear(&mut self) {
        if let Some(inner) = self.0.as_deref_mut() {
            match inner {
                NodeExtInner::One(..) => self.0 = None,
                NodeExtInner::Map(map) => map.clear(),
            }
        }
    }

    #[inline]
    fn contains<T: Extension>(&self) -> bool {
        let Some(inner) = self.0.as_deref() else {
            return false;
        };
        let key = TypeKey::of::<T>();
        match inner {
            NodeExtInner::One(k, _) => *k == key,
            NodeExtInner::Map(map) => map.contains_key(&key),
        }
    }

    #[inline]
    fn get<T: Extension>(&self) -> Option<&T> {
        let inner = self.0.as_deref()?;
        let key = TypeKey::of::<T>();
        match inner {
            NodeExtInner::One(k, v) => (*k == key).then(|| v.downcast_ref::<T>()).flatten(),
            NodeExtInner::Map(map) => map.get(&key)?.downcast_ref::<T>(),
        }
    }

    #[inline]
    fn get_mut<T: Extension>(&mut self) -> Option<&mut T> {
        let inner = self.0.as_deref_mut()?;
        let key = TypeKey::of::<T>();
        match inner {
            NodeExtInner::One(k, v) => (*k == key).then(|| v.downcast_mut::<T>()).flatten(),
            NodeExtInner::Map(map) => map.get_mut(&key)?.downcast_mut::<T>(),
        }
    }

    fn get_or_insert_with<T: Extension>(&mut self, f: impl FnOnce() -> T) -> &mut T {
        let key = TypeKey::of::<T>();
        match self.0.as_deref() {
            Some(NodeExtInner::One(k, _)) if *k == key => {
                let Some(NodeExtInner::One(_, v)) = self.0.as_deref_mut() else {
                    unreachable!()
                };
                return v.downcast_mut::<T>().unwrap();
            }
            Some(NodeExtInner::Map(_)) => {
                let Some(NodeExtInner::Map(map)) = self.0.as_deref_mut() else {
                    unreachable!()
                };
                let result = map.entry(key).or_insert_with(|| Box::new(f()));
                return result.downcast_mut::<T>().unwrap();
            }
            _ => {}
        }

        // Evaluate `f` before mutating `self` so panics leave existing entries intact.
        let value: Box<dyn Extension> = Box::new(f());
        match self.0.take() {
            None => {
                self.0 = Some(Box::new(NodeExtInner::One(key, value)));
                let Some(NodeExtInner::One(_, v)) = self.0.as_deref_mut() else {
                    unreachable!()
                };
                v.downcast_mut::<T>().unwrap()
            }
            Some(mut boxed) => {
                match std::mem::replace(&mut *boxed, NodeExtInner::Map(ExtMap::default())) {
                    NodeExtInner::One(k1, v1) => {
                        let NodeExtInner::Map(map) = &mut *boxed else {
                            unreachable!()
                        };
                        map.reserve(2);
                        map.insert(k1, v1);
                        map.insert(key, value);
                        self.0 = Some(boxed);
                        let Some(NodeExtInner::Map(map)) = self.0.as_deref_mut() else {
                            unreachable!()
                        };
                        map.get_mut(&key).unwrap().downcast_mut::<T>().unwrap()
                    }
                    NodeExtInner::Map(_) => unreachable!(),
                }
            }
        }
    }

    fn insert<T: Extension>(&mut self, value: T) -> Option<T> {
        let key = TypeKey::of::<T>();
        match self.0.as_deref_mut() {
            Some(NodeExtInner::One(k, v)) if *k == key => {
                let old = std::mem::replace(v, Box::new(value));
                return Some(*old.downcast::<T>().unwrap());
            }
            Some(NodeExtInner::Map(map)) => {
                let old = map.insert(key, Box::new(value))?;
                return Some(*old.downcast::<T>().unwrap());
            }
            _ => {}
        }

        let val: Box<dyn Extension> = Box::new(value);
        match self.0.take() {
            None => {
                self.0 = Some(Box::new(NodeExtInner::One(key, val)));
            }
            Some(mut boxed) => {
                match std::mem::replace(&mut *boxed, NodeExtInner::Map(ExtMap::default())) {
                    NodeExtInner::One(k1, v1) => {
                        let NodeExtInner::Map(map) = &mut *boxed else {
                            unreachable!()
                        };
                        map.reserve(2);
                        map.insert(k1, v1);
                        map.insert(key, val);
                        self.0 = Some(boxed);
                    }
                    NodeExtInner::Map(_) => unreachable!(),
                }
            }
        }
        None
    }

    fn remove<T: Extension>(&mut self) -> Option<T> {
        let key = TypeKey::of::<T>();
        match self.0.as_deref_mut()? {
            NodeExtInner::One(k, _) if *k == key => {
                let Some(boxed) = self.0.take() else {
                    unreachable!()
                };
                let NodeExtInner::One(_, v) = *boxed else {
                    unreachable!()
                };
                Some(*v.downcast::<T>().unwrap())
            }
            NodeExtInner::One(..) => None,
            NodeExtInner::Map(map) => {
                let old = map.remove(&key)?;
                Some(*old.downcast::<T>().unwrap())
            }
        }
    }

    fn fmt_map(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut m = f.debug_map();
        if let Some(inner) = self.0.as_deref() {
            match inner {
                NodeExtInner::One(k, v) => {
                    m.entry(k, v);
                }
                NodeExtInner::Map(map) => {
                    for (k, v) in map.iter() {
                        m.entry(k, v);
                    }
                }
            }
        }
        m.finish()
    }
}

macro_rules! custom_extension_set {
    ($(#[$meta:meta])* $name: ident, $storage: ty) => {
        $(#[$meta])*
        #[derive(Default)]
        pub struct $name($storage);

        impl Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                struct Entries<'a>(&'a $storage);
                impl Debug for Entries<'_> {
                    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        self.0.fmt_map(f)
                    }
                }
                f.debug_tuple(stringify!($name))
                    .field(&Entries(&self.0))
                    .finish()
            }
        }

        impl $name {
            /// Create an empty extension set.
            #[must_use]
            pub fn new() -> Self {
                Self::default()
            }

            /// Return `true` if no extensions are stored.
            #[must_use]
            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }

            /// Return the number of stored extensions.
            #[must_use]
            pub fn len(&self) -> usize {
                self.0.len()
            }

            /// Remove all stored extensions.
            pub fn clear(&mut self) {
                self.0.clear();
            }

            /// Return `true` if an extension of type `T` is present.
            #[must_use]
            pub fn contains<T: Extension>(&self) -> bool {
                self.0.contains::<T>()
            }

            /// Borrow the stored extension of type `T`, if present.
            #[must_use]
            pub fn get<T: Extension>(&self) -> Option<&T> {
                self.0.get::<T>()
            }

            /// Mutably borrow the stored extension of type `T`, if present.
            #[must_use]
            pub fn get_mut<T: Extension>(&mut self) -> Option<&mut T> {
                self.0.get_mut::<T>()
            }

            /// Borrow the extension of type `T`, inserting `value` if absent.
            pub fn get_or_insert<T: Extension>(&mut self, value: T) -> &mut T {
                self.0.get_or_insert_with(|| value)
            }

            /// Borrow the extension of type `T`, inserting `f()` if absent.
            pub fn get_or_insert_with<T: Extension>(&mut self, f: impl FnOnce() -> T) -> &mut T {
                self.0.get_or_insert_with(f)
            }

            /// Borrow the extension of type `T`, inserting `T::default()` if absent.
            pub fn get_or_insert_default<T: Extension + Default>(&mut self) -> &mut T {
                self.0.get_or_insert_with(T::default)
            }

            /// Insert `value`, returning any previous extension of type `T`.
            pub fn insert<T: Extension>(&mut self, value: T) -> Option<T> {
                self.0.insert(value)
            }

            /// Remove and return the extension of type `T`, if present.
            pub fn remove<T: Extension>(&mut self) -> Option<T> {
                self.0.remove::<T>()
            }
        }
    };
}

// see https://github.com/malobre/erased_set for inspiration and API
// see https://lucumr.pocoo.org/2022/1/7/as-any-hack/ for additional impl details
macro_rules! extension_set {
    ($(#[$meta:meta])* $name: ident) => {
        $(#[$meta])*
        #[derive(Debug, Default)]
        pub struct $name(crate::common::extset::ExtMap);

        impl $name {
            /// Create an empty extension set.
            #[must_use]
            pub fn new() -> Self {
                Self::default()
            }

            /// Return `true` if no extensions are stored.
            #[must_use]
            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }

            /// Return the number of stored extensions.
            #[must_use]
            pub fn len(&self) -> usize {
                self.0.len()
            }

            /// Remove all stored extensions.
            pub fn clear(&mut self) {
                self.0.clear();
            }

            /// Return `true` if an extension of type `T` is present.
            #[must_use]
            pub fn contains<T: Extension>(&self) -> bool {
                let key = crate::common::TypeKey::of::<T>();
                self.0.contains_key(&key)
            }

            /// Borrow the stored extension of type `T`, if present.
            #[must_use]
            pub fn get<T: Extension>(&self) -> Option<&T> {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.get(&key)?;
                result.downcast_ref::<T>()
            }

            /// Mutably borrow the stored extension of type `T`, if present.
            #[must_use]
            pub fn get_mut<T: Extension>(&mut self) -> Option<&mut T> {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.get_mut(&key)?;
                result.downcast_mut::<T>()
            }

            /// Borrow the extension of type `T`, inserting `value` if absent.
            pub fn get_or_insert<T: Extension>(&mut self, value: T) -> &mut T {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.entry(key).or_insert_with(|| Box::new(value));
                result.downcast_mut::<T>().unwrap()
            }

            /// Borrow the extension of type `T`, inserting `f()` if absent.
            pub fn get_or_insert_with<T: Extension>(&mut self, f: impl FnOnce() -> T) -> &mut T {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.entry(key).or_insert_with(|| Box::new(f()));
                result.downcast_mut::<T>().unwrap()
            }

            /// Borrow the extension of type `T`, inserting `T::default()` if absent.
            pub fn get_or_insert_default<T: Extension + Default>(&mut self) -> &mut T {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.entry(key).or_insert_with(|| Box::<T>::default());
                result.downcast_mut::<T>().unwrap()
            }

            /// Insert `value`, returning any previous extension of type `T`.
            pub fn insert<T: Extension>(&mut self, value: T) -> Option<T> {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.insert(key, Box::new(value))?;
                Some(*result.downcast::<T>().unwrap())
            }

            /// Remove and return the extension of type `T`, if present.
            pub fn remove<T: Extension>(&mut self) -> Option<T> {
                let key = crate::common::TypeKey::of::<T>();
                let result = self.0.remove(&key)?;
                Some(*result.downcast::<T>().unwrap())
            }
        }
    };
}

extension_set!(
    /// Extension storage for the entire parser (only writable at init).
    MarkdownItExtSet
);

custom_extension_set!(
    /// Extension storage for an arbitrary AST node.
    NodeExtSet,
    NodeExtSlimStorage
);

custom_extension_set!(
    /// Extension storage for an inline context.
    InlineRootExtSet,
    SessionExtStorage
);

extension_set!(
    /// Extension storage for a block context.
    RootExtSet
);

extension_set!(
    /// Extension storage for a renderer context.
    RenderExtSet
);

#[cfg(test)]
#[allow(unreachable_pub)] // the test-only `extension_set!` expansion always emits `pub`
mod tests {
    use std::mem::size_of;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        Extension,
        InlineRootExtSet,
        MarkdownItExtSet,
        NodeExtSet,
        RenderExtSet,
        RootExtSet,
    };

    extension_set!(TestExtSet);

    #[derive(Debug)]
    struct DropCounterA(Arc<AtomicUsize>);
    impl Drop for DropCounterA {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[derive(Debug)]
    struct DropCounterB(Arc<AtomicUsize>);
    impl Drop for DropCounterB {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[derive(Debug)]
    struct DropCounterC(Arc<AtomicUsize>);
    impl Drop for DropCounterC {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn extension_types_do_not_require_marker_impls() {
        #[derive(Debug, PartialEq, Eq)]
        struct State(u8);

        let mut markdown_it = MarkdownItExtSet::new();
        let mut node = NodeExtSet::new();
        let mut inline_root = InlineRootExtSet::new();
        let mut root = RootExtSet::new();
        let mut render = RenderExtSet::new();

        markdown_it.insert(State(1));
        node.insert(State(2));
        inline_root.insert(State(3));
        root.insert(State(4));
        render.insert(State(5));

        assert_eq!(markdown_it.get::<State>(), Some(&State(1)));
        assert_eq!(node.get::<State>(), Some(&State(2)));
        assert_eq!(inline_root.get::<State>(), Some(&State(3)));
        assert_eq!(root.get::<State>(), Some(&State(4)));
        assert_eq!(render.get::<State>(), Some(&State(5)));
    }

    #[test]
    fn node_ext_set_stays_compact() {
        assert_eq!(size_of::<NodeExtSet>(), size_of::<usize>());
    }

    #[test]
    fn inline_ext_set_transitions_drops_and_recovers_from_panics() {
        let drops = Arc::new(AtomicUsize::new(0));
        {
            let mut set = InlineRootExtSet::new();
            // Panic on Empty leaves set empty.
            assert!(
                catch_unwind(AssertUnwindSafe(|| {
                    set.get_or_insert_with::<DropCounterA>(|| panic!("boom0"));
                }))
                .is_err()
            );
            assert!(set.is_empty());

            // Empty -> One, replace, panic on One -> Two
            set.insert(DropCounterA(Arc::clone(&drops)));
            assert_eq!(set.len(), 1);
            let old = set.insert(DropCounterA(Arc::clone(&drops)));
            assert!(old.is_some());
            drop(old);
            assert_eq!(drops.load(Ordering::Relaxed), 1);

            assert!(
                catch_unwind(AssertUnwindSafe(|| {
                    set.get_or_insert_with::<DropCounterB>(|| panic!("boom1"));
                }))
                .is_err()
            );
            assert_eq!(set.len(), 1);
            assert!(set.contains::<DropCounterA>());

            // One -> Two, panic on Two -> Map, remove back to One, re-promote to Map
            set.get_or_insert_with(|| DropCounterB(Arc::clone(&drops)));
            assert_eq!(set.len(), 2);
            assert!(
                catch_unwind(AssertUnwindSafe(|| {
                    set.get_or_insert_with::<DropCounterC>(|| panic!("boom2"));
                }))
                .is_err()
            );
            assert_eq!(set.len(), 2);

            let removed = set.remove::<DropCounterA>();
            assert!(removed.is_some());
            drop(removed);
            assert_eq!(drops.load(Ordering::Relaxed), 2);
            assert_eq!(set.len(), 1);
            assert!(set.contains::<DropCounterB>());

            set.insert(DropCounterA(Arc::clone(&drops)));
            set.insert(DropCounterC(Arc::clone(&drops)));
            assert_eq!(set.len(), 3);
            assert!(set.contains::<DropCounterA>());
            assert!(set.contains::<DropCounterB>());
            assert!(set.contains::<DropCounterC>());

            // Clear on Map drops all entries and keeps set reusable.
            set.clear();
            assert!(set.is_empty());
            assert_eq!(drops.load(Ordering::Relaxed), 5);

            set.insert(DropCounterA(Arc::clone(&drops)));
            assert_eq!(set.len(), 1);
        }
        assert_eq!(drops.load(Ordering::Relaxed), 6);
    }

    #[test]
    fn node_ext_set_transitions_drops_and_recovers_from_panics() {
        let drops = Arc::new(AtomicUsize::new(0));
        {
            let mut set = NodeExtSet::new();
            assert!(
                catch_unwind(AssertUnwindSafe(|| {
                    set.get_or_insert_with::<DropCounterA>(|| panic!("boom0"));
                }))
                .is_err()
            );
            assert!(set.is_empty());

            set.insert(DropCounterA(Arc::clone(&drops)));
            assert!(
                catch_unwind(AssertUnwindSafe(|| {
                    set.get_or_insert_with::<DropCounterB>(|| panic!("boom1"));
                }))
                .is_err()
            );
            assert_eq!(set.len(), 1);
            assert!(set.contains::<DropCounterA>());

            // One -> Map promotion reuses the boxed inner cleanly.
            set.get_or_insert_with(|| DropCounterB(Arc::clone(&drops)));
            set.insert(DropCounterC(Arc::clone(&drops)));
            assert_eq!(set.len(), 3);
            let old = set.insert(DropCounterB(Arc::clone(&drops)));
            assert!(old.is_some());
            drop(old);
            assert_eq!(drops.load(Ordering::Relaxed), 1);

            let removed = set.remove::<DropCounterA>();
            assert!(removed.is_some());
            drop(removed);
            assert_eq!(drops.load(Ordering::Relaxed), 2);
            assert_eq!(set.len(), 2);

            set.clear();
            assert!(set.is_empty());
            assert_eq!(drops.load(Ordering::Relaxed), 4);
        }
        assert_eq!(drops.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn debug_format_matches_across_all_ext_set_kinds() {
        let mut node = NodeExtSet::new();
        node.insert(42);
        node.insert("test");
        let s = format!("{node:?}");
        assert!(
            s == "NodeExtSet({i32: 42, &str: \"test\"})"
                || s == "NodeExtSet({&str: \"test\", i32: 42})"
        );

        let mut inline = InlineRootExtSet::new();
        inline.insert(42);
        inline.insert("test");
        let s = format!("{inline:?}");
        assert!(
            s == "InlineRootExtSet({i32: 42, &str: \"test\"})"
                || s == "InlineRootExtSet({&str: \"test\", i32: 42})"
        );
    }

    #[test]
    fn empty_set() {
        let set = TestExtSet::new();
        assert_eq!(set.len(), 0);
        assert!(set.is_empty());
    }

    #[test]
    fn insert_elements() {
        let mut set = TestExtSet::new();
        set.insert(42u8);
        assert_eq!(set.len(), 1);
        assert!(!set.is_empty());
        set.insert(42u16);
        assert_eq!(set.len(), 2);
        assert!(!set.is_empty());
    }

    #[test]
    fn contains() {
        let mut set = TestExtSet::new();
        set.insert(42u8);
        assert!(!set.contains::<u16>());
        set.insert(42u16);
        assert!(set.contains::<u16>());
        set.remove::<u16>();
        assert!(!set.contains::<u16>());
    }

    #[test]
    fn get() {
        let mut set = TestExtSet::new();
        set.insert(42u8);
        assert_eq!(set.get::<u16>(), None);
        set.insert(42u16);
        set.insert(123u16);
        assert_eq!(set.get::<u16>(), Some(&123u16));
    }

    #[test]
    fn get_mut() {
        let mut set = TestExtSet::new();
        set.insert(42u16);
        *set.get_mut::<u16>().unwrap() = 123u16;
        assert_eq!(set.get::<u16>(), Some(&123u16));
    }

    #[test]
    fn or_insert() {
        let mut set = TestExtSet::new();
        set.insert(123u8);
        assert_eq!(set.get_or_insert(0u8), &mut 123u8);
        assert_eq!(set.get_or_insert_default::<u8>(), &mut 123u8);
        assert_eq!(set.get_or_insert_with(|| 0u8), &mut 123u8);
        set.clear();
        assert_eq!(set.get_or_insert(10u8), &mut 10u8);
        set.clear();
        assert_eq!(set.get_or_insert_with(|| 20u8), &mut 20u8);
        set.clear();
        assert_eq!(set.get_or_insert_default::<u8>(), &mut 0u8);
    }

    #[test]
    fn different_types_stored_once() {
        let mut set = TestExtSet::new();
        set.insert("foo");
        set.insert("bar");
        set.insert("quux");
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn zero_sized_types() {
        #[derive(Debug, PartialEq, Eq)]
        struct A;
        #[derive(Debug, PartialEq, Eq)]
        struct B;
        let mut set = TestExtSet::new();
        set.insert(A);
        set.insert(B);
        assert_eq!(set.len(), 2);
        assert_eq!(set.get::<A>(), Some(&A));
    }

    #[test]
    fn clear() {
        let mut set = TestExtSet::new();
        set.insert(42u8);
        set.insert(42u16);
        assert_eq!(set.len(), 2);
        set.clear();
        assert_eq!(set.len(), 0);
    }

    #[test]
    fn debug() {
        let mut set = TestExtSet::new();
        set.insert(42);
        set.insert("test");
        let str = format!("{:?}", set);
        // there are no guarantees about field order, so check both
        assert!(
            str == "TestExtSet({i32: 42, &str: \"test\"})"
                || str == "TestExtSet({&str: \"test\", i32: 42})"
        );
    }
}
