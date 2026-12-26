//! Extension sets
//!
//! These things allow you to put custom data inside internal markdown-it structures.
//!

use std::collections::HashMap;
use std::fmt::{self, Debug};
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

type Entry = (TypeKey, Box<dyn Extension>);
type ExtMap = HashMap<TypeKey, Box<dyn Extension>, BuildHasherDefault<TypeIdHasher>>;

/// Type-erased storage backing every `*ExtSet` wrapper.
///
/// Keeping storage operations non-generic avoids monomorphizing state transitions
/// for every extension type `T` while preserving thin `#[inline]` downcast wrappers.
trait ExtStorage: Default {
    fn is_empty(&self) -> bool;
    fn len(&self) -> usize;
    fn clear(&mut self);
    fn contains_key(&self, key: TypeKey) -> bool;
    fn get_raw(&self, key: TypeKey) -> Option<&dyn Extension>;
    fn get_raw_mut(&mut self, key: TypeKey) -> Option<&mut dyn Extension>;
    fn get_or_insert_raw_with(
        &mut self,
        key: TypeKey,
        make: impl FnOnce() -> Box<dyn Extension>,
    ) -> &mut dyn Extension;
    fn insert_raw(&mut self, key: TypeKey, value: Box<dyn Extension>)
    -> Option<Box<dyn Extension>>;
    fn remove_raw(&mut self, key: TypeKey) -> Option<Box<dyn Extension>>;
    fn fmt_map(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}

impl ExtStorage for ExtMap {
    #[inline]
    fn is_empty(&self) -> bool {
        HashMap::is_empty(self)
    }

    #[inline]
    fn len(&self) -> usize {
        HashMap::len(self)
    }

    #[inline]
    fn clear(&mut self) {
        HashMap::clear(self);
    }

    #[inline]
    fn contains_key(&self, key: TypeKey) -> bool {
        HashMap::contains_key(self, &key)
    }

    #[inline]
    fn get_raw(&self, key: TypeKey) -> Option<&dyn Extension> {
        HashMap::get(self, &key).map(Box::as_ref)
    }

    #[inline]
    fn get_raw_mut(&mut self, key: TypeKey) -> Option<&mut dyn Extension> {
        HashMap::get_mut(self, &key).map(Box::as_mut)
    }

    #[inline]
    fn get_or_insert_raw_with(
        &mut self,
        key: TypeKey,
        make: impl FnOnce() -> Box<dyn Extension>,
    ) -> &mut dyn Extension {
        self.entry(key).or_insert_with(make).as_mut()
    }

    #[inline]
    fn insert_raw(
        &mut self,
        key: TypeKey,
        value: Box<dyn Extension>,
    ) -> Option<Box<dyn Extension>> {
        HashMap::insert(self, key, value)
    }

    #[inline]
    fn remove_raw(&mut self, key: TypeKey) -> Option<Box<dyn Extension>> {
        HashMap::remove(self, &key)
    }

    fn fmt_map(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// Session extension storage (`InlineRootExtSet`): sessions hold <= 2 entries
/// across measured corpora and live off-arena, so inlining 2 packed slots avoids
/// per-session `HashMap` allocations without growing `Node`.
///
/// Invariant for `Inline([s0, s1])`: entries are packed from the front, so
/// `s0.is_none()` implies `s1.is_none()`.
enum SessionExtStorage {
    Inline([Option<Entry>; 2]),
    Map(Box<ExtMap>),
}

impl Default for SessionExtStorage {
    #[inline]
    fn default() -> Self {
        Self::Inline([None, None])
    }
}

impl SessionExtStorage {
    // Keep the hash table lookup out of the common inline path.
    #[inline(never)]
    fn map_get_or_insert_with(
        map: &mut ExtMap,
        key: TypeKey,
        make: impl FnOnce() -> Box<dyn Extension>,
    ) -> &mut dyn Extension {
        map.entry(key).or_insert_with(make).as_mut()
    }

    #[cold]
    #[inline(never)]
    fn promote_and_insert(
        &mut self,
        key: TypeKey,
        value: Box<dyn Extension>,
    ) -> &mut dyn Extension {
        let mut map = Box::new(ExtMap::with_capacity_and_hasher(3, Default::default()));
        if let Self::Inline(slots) = std::mem::take(self) {
            for (k, v) in slots.into_iter().flatten() {
                map.insert(k, v);
            }
        }
        *self = Self::Map(map);
        match self {
            Self::Map(map) => map.entry(key).or_insert(value).as_mut(),
            Self::Inline(_) => unreachable!(),
        }
    }
}

impl ExtStorage for SessionExtStorage {
    #[inline]
    fn is_empty(&self) -> bool {
        match self {
            Self::Inline([slot0, _]) => slot0.is_none(),
            Self::Map(map) => map.is_empty(),
        }
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Inline([None, _]) => 0,
            Self::Inline([Some(_), None]) => 1,
            Self::Inline([Some(_), Some(_)]) => 2,
            Self::Map(map) => map.len(),
        }
    }

    #[inline]
    fn clear(&mut self) {
        match self {
            Self::Inline(slots) => *slots = [None, None],
            Self::Map(map) => map.clear(),
        }
    }

    #[inline]
    fn contains_key(&self, key: TypeKey) -> bool {
        match self {
            Self::Inline([Some((k0, _)), s1]) => {
                *k0 == key || s1.as_ref().is_some_and(|(k1, _)| *k1 == key)
            }
            Self::Inline([None, _]) => false,
            Self::Map(map) => map.contains_key(&key),
        }
    }

    #[inline]
    fn get_raw(&self, key: TypeKey) -> Option<&dyn Extension> {
        match self {
            Self::Inline([Some((k0, v0)), s1]) => {
                if *k0 == key {
                    Some(v0.as_ref())
                } else {
                    s1.as_ref()
                        .filter(|(k1, _)| *k1 == key)
                        .map(|(_, v1)| v1.as_ref())
                }
            }
            Self::Inline([None, _]) => None,
            Self::Map(map) => map.get(&key).map(Box::as_ref),
        }
    }

    #[inline]
    fn get_raw_mut(&mut self, key: TypeKey) -> Option<&mut dyn Extension> {
        match self {
            Self::Inline([Some((k0, v0)), s1]) => {
                if *k0 == key {
                    Some(v0.as_mut())
                } else {
                    s1.as_mut()
                        .filter(|(k1, _)| *k1 == key)
                        .map(|(_, v1)| v1.as_mut())
                }
            }
            Self::Inline([None, _]) => None,
            Self::Map(map) => map.get_mut(&key).map(Box::as_mut),
        }
    }

    fn get_or_insert_raw_with(
        &mut self,
        key: TypeKey,
        make: impl FnOnce() -> Box<dyn Extension>,
    ) -> &mut dyn Extension {
        match self {
            // Decide whether to promote before borrowing a slot for the return value.
            Self::Inline([Some((k, _)), second])
                if *k != key && second.as_ref().is_some_and(|(other, _)| *other != key) =>
            {
                self.promote_and_insert(key, make())
            }
            Self::Inline([Some((k, value)), second]) => {
                if *k == key {
                    value.as_mut()
                } else {
                    second.get_or_insert_with(|| (key, make())).1.as_mut()
                }
            }
            Self::Inline([first, _]) => first.insert((key, make())).1.as_mut(),
            Self::Map(map) => Self::map_get_or_insert_with(map, key, make),
        }
    }

    fn insert_raw(
        &mut self,
        key: TypeKey,
        value: Box<dyn Extension>,
    ) -> Option<Box<dyn Extension>> {
        match self {
            Self::Inline([Some((k0, v0)), _]) if *k0 == key => Some(std::mem::replace(v0, value)),
            Self::Inline([_, Some((k1, v1))]) if *k1 == key => Some(std::mem::replace(v1, value)),
            Self::Inline([slot @ None, _]) | Self::Inline([_, slot @ None]) => {
                *slot = Some((key, value));
                None
            }
            Self::Inline(_) => {
                self.promote_and_insert(key, value);
                None
            }
            Self::Map(map) => map.insert(key, value),
        }
    }

    fn remove_raw(&mut self, key: TypeKey) -> Option<Box<dyn Extension>> {
        match self {
            Self::Inline([s0, s1]) => {
                if s0.as_ref().is_some_and(|(k, _)| *k == key) {
                    let removed = s0.take().map(|(_, v)| v);
                    *s0 = s1.take();
                    removed
                } else if s1.as_ref().is_some_and(|(k, _)| *k == key) {
                    s1.take().map(|(_, v)| v)
                } else {
                    None
                }
            }
            Self::Map(map) => map.remove(&key),
        }
    }

    fn fmt_map(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut m = f.debug_map();
        match self {
            Self::Inline(slots) => {
                for (k, v) in slots.iter().flatten() {
                    m.entry(k, v);
                }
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
    One(Entry),
    Map(ExtMap),
}

impl NodeExtInner {
    #[cold]
    #[inline(never)]
    fn promote_and_insert(
        &mut self,
        key: TypeKey,
        value: Box<dyn Extension>,
    ) -> &mut dyn Extension {
        let mut map = ExtMap::with_capacity_and_hasher(2, Default::default());
        if let Self::One((k1, v1)) = std::mem::replace(self, Self::Map(ExtMap::default())) {
            map.insert(k1, v1);
        }
        map.insert(key, value);
        *self = Self::Map(map);
        match self {
            Self::Map(map) => map.get_mut(&key).unwrap().as_mut(),
            Self::One(_) => unreachable!(),
        }
    }
}

#[derive(Default)]
struct NodeExtSlimStorage(Option<Box<NodeExtInner>>);

impl ExtStorage for NodeExtSlimStorage {
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn len(&self) -> usize {
        match self.0.as_deref() {
            None => 0,
            Some(NodeExtInner::One(_)) => 1,
            Some(NodeExtInner::Map(map)) => map.len(),
        }
    }

    #[inline]
    fn clear(&mut self) {
        if let Some(inner) = self.0.as_deref_mut() {
            match inner {
                NodeExtInner::One(_) => self.0 = None,
                NodeExtInner::Map(map) => map.clear(),
            }
        }
    }

    #[inline]
    fn contains_key(&self, key: TypeKey) -> bool {
        match self.0.as_deref() {
            None => false,
            Some(NodeExtInner::One((k, _))) => *k == key,
            Some(NodeExtInner::Map(map)) => map.contains_key(&key),
        }
    }

    #[inline]
    fn get_raw(&self, key: TypeKey) -> Option<&dyn Extension> {
        match self.0.as_deref()? {
            NodeExtInner::One((k, v)) => (*k == key).then_some(v.as_ref()),
            NodeExtInner::Map(map) => map.get(&key).map(Box::as_ref),
        }
    }

    #[inline]
    fn get_raw_mut(&mut self, key: TypeKey) -> Option<&mut dyn Extension> {
        match self.0.as_deref_mut()? {
            NodeExtInner::One((k, v)) => (*k == key).then_some(v.as_mut()),
            NodeExtInner::Map(map) => map.get_mut(&key).map(Box::as_mut),
        }
    }

    fn get_or_insert_raw_with(
        &mut self,
        key: TypeKey,
        make: impl FnOnce() -> Box<dyn Extension>,
    ) -> &mut dyn Extension {
        match &mut self.0 {
            slot @ None => {
                // Evaluate `make` before mutating `self` so panics leave existing entries intact.
                let value = make();
                match slot
                    .insert(Box::new(NodeExtInner::One((key, value))))
                    .as_mut()
                {
                    NodeExtInner::One((_, v)) => v.as_mut(),
                    NodeExtInner::Map(_) => unreachable!(),
                }
            }
            Some(boxed) => {
                let inner = boxed.as_mut();
                match inner {
                    NodeExtInner::One((k, _)) if *k != key => inner.promote_and_insert(key, make()),
                    NodeExtInner::One((_, v)) => v.as_mut(),
                    NodeExtInner::Map(map) => map.entry(key).or_insert_with(make).as_mut(),
                }
            }
        }
    }

    fn insert_raw(
        &mut self,
        key: TypeKey,
        value: Box<dyn Extension>,
    ) -> Option<Box<dyn Extension>> {
        match &mut self.0 {
            slot @ None => {
                *slot = Some(Box::new(NodeExtInner::One((key, value))));
                None
            }
            Some(boxed) => match boxed.as_mut() {
                NodeExtInner::One((k, v)) if *k == key => Some(std::mem::replace(v, value)),
                inner @ NodeExtInner::One(_) => {
                    inner.promote_and_insert(key, value);
                    None
                }
                NodeExtInner::Map(map) => map.insert(key, value),
            },
        }
    }

    fn remove_raw(&mut self, key: TypeKey) -> Option<Box<dyn Extension>> {
        match self.0.as_deref_mut()? {
            NodeExtInner::One((k, _)) if *k == key => match *self.0.take()? {
                NodeExtInner::One((_, v)) => Some(v),
                NodeExtInner::Map(_) => None,
            },
            NodeExtInner::One(_) => None,
            NodeExtInner::Map(map) => map.remove(&key),
        }
    }

    fn fmt_map(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut m = f.debug_map();
        if let Some(inner) = self.0.as_deref() {
            match inner {
                NodeExtInner::One((k, v)) => {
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

// see https://github.com/malobre/erased_set for inspiration and API
// see https://lucumr.pocoo.org/2022/1/7/as-any-hack/ for additional impl details
macro_rules! extension_set {
    ($(#[$meta:meta])* $name:ident) => {
        extension_set!($(#[$meta])* $name, crate::common::extset::ExtMap);
    };
    ($(#[$meta:meta])* $name:ident, $storage:ty) => {
        $(#[$meta])*
        #[derive(Default)]
        pub struct $name($storage);

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                struct Entries<'a>(&'a $storage);
                impl std::fmt::Debug for Entries<'_> {
                    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        crate::common::extset::ExtStorage::fmt_map(self.0, f)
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
            #[inline]
            pub fn is_empty(&self) -> bool {
                crate::common::extset::ExtStorage::is_empty(&self.0)
            }

            /// Return the number of stored extensions.
            #[must_use]
            #[inline]
            pub fn len(&self) -> usize {
                crate::common::extset::ExtStorage::len(&self.0)
            }

            /// Remove all stored extensions.
            #[inline]
            pub fn clear(&mut self) {
                crate::common::extset::ExtStorage::clear(&mut self.0)
            }

            /// Return `true` if an extension of type `T` is present.
            #[must_use]
            #[inline]
            pub fn contains<T: Extension>(&self) -> bool {
                crate::common::extset::ExtStorage::contains_key(
                    &self.0,
                    crate::common::TypeKey::of::<T>(),
                )
            }

            /// Borrow the stored extension of type `T`, if present.
            #[must_use]
            #[inline]
            pub fn get<T: Extension>(&self) -> Option<&T> {
                crate::common::extset::ExtStorage::get_raw(
                    &self.0,
                    crate::common::TypeKey::of::<T>(),
                )?
                .downcast_ref::<T>()
            }

            /// Mutably borrow the stored extension of type `T`, if present.
            #[must_use]
            #[inline]
            pub fn get_mut<T: Extension>(&mut self) -> Option<&mut T> {
                crate::common::extset::ExtStorage::get_raw_mut(
                    &mut self.0,
                    crate::common::TypeKey::of::<T>(),
                )?
                .downcast_mut::<T>()
            }

            /// Borrow the extension of type `T`, inserting `value` if absent.
            #[inline]
            pub fn get_or_insert<T: Extension>(&mut self, value: T) -> &mut T {
                self.get_or_insert_with(|| value)
            }

            /// Borrow the extension of type `T`, inserting `f()` if absent.
            #[inline]
            pub fn get_or_insert_with<T: Extension>(&mut self, f: impl FnOnce() -> T) -> &mut T {
                crate::common::extset::ExtStorage::get_or_insert_raw_with(
                    &mut self.0,
                    crate::common::TypeKey::of::<T>(),
                    || Box::new(f()),
                )
                .downcast_mut::<T>()
                .unwrap()
            }

            /// Borrow the extension of type `T`, inserting `T::default()` if absent.
            #[inline]
            pub fn get_or_insert_default<T: Extension + Default>(&mut self) -> &mut T {
                self.get_or_insert_with(T::default)
            }

            /// Insert `value`, returning any previous extension of type `T`.
            #[inline]
            pub fn insert<T: Extension>(&mut self, value: T) -> Option<T> {
                let old = crate::common::extset::ExtStorage::insert_raw(
                    &mut self.0,
                    crate::common::TypeKey::of::<T>(),
                    Box::new(value),
                )?;
                Some(*old.downcast::<T>().unwrap())
            }

            /// Remove and return the extension of type `T`, if present.
            #[inline]
            pub fn remove<T: Extension>(&mut self) -> Option<T> {
                let old = crate::common::extset::ExtStorage::remove_raw(
                    &mut self.0,
                    crate::common::TypeKey::of::<T>(),
                )?;
                Some(*old.downcast::<T>().unwrap())
            }
        }
    };
}

extension_set!(
    /// Extension storage for the entire parser (only writable at init).
    MarkdownItExtSet
);

extension_set!(
    /// Extension storage for an arbitrary AST node.
    NodeExtSet,
    NodeExtSlimStorage
);

extension_set!(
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
    fn inline_ext_set_packed_slots_cover_both_positions() {
        let mut set = InlineRootExtSet::new();
        assert_eq!(set.remove::<u8>(), None);

        // Insert two entries, mutate and hit both inline slots.
        assert_eq!(set.insert(1u8), None);
        assert_eq!(set.insert(2u16), None);
        *set.get_mut::<u8>().unwrap() = 10;
        *set.get_mut::<u16>().unwrap() = 20;
        assert_eq!(set.get_or_insert(99u8), &mut 10);
        assert_eq!(set.get_or_insert(99u16), &mut 20);
        assert_eq!(set.insert(11u8), Some(10));
        assert_eq!(set.insert(22u16), Some(20));

        // Removing slot 1 leaves slot 0 intact; re-inserting uses slot 1 again.
        assert_eq!(set.remove::<u16>(), Some(22));
        assert_eq!(set.len(), 1);
        assert_eq!(set.get::<u8>(), Some(&11));
        assert_eq!(set.get::<u16>(), None);
        assert_eq!(set.insert(33u16), None);

        // Removing slot 0 shifts slot 1 down to slot 0, preserving the packed invariant.
        assert_eq!(set.remove::<u8>(), Some(11));
        assert_eq!(set.len(), 1);
        assert!(!set.is_empty());
        assert_eq!(set.get::<u8>(), None);
        assert_eq!(set.get::<u16>(), Some(&33));
        assert_eq!(set.remove::<u32>(), None);
        assert_eq!(set.remove::<u16>(), Some(33));
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
    }

    #[test]
    fn inline_get_or_insert_is_lazy_across_promotion() {
        let mut set = InlineRootExtSet::new();
        set.get_or_insert(1u8);
        set.get_or_insert(2u16);
        assert_eq!(*set.get_or_insert_with::<u8>(|| panic!("first slot")), 1);
        assert_eq!(*set.get_or_insert_with::<u16>(|| panic!("second slot")), 2);

        *set.get_or_insert_with(|| 3u32) += 1;
        assert_eq!(*set.get_or_insert_with::<u32>(|| panic!("map hit")), 4);
        assert_eq!(*set.get_or_insert_with(|| 5u64), 5);
        assert_eq!(set.get::<u8>(), Some(&1));
        assert_eq!(set.get::<u16>(), Some(&2));
        assert_eq!(set.len(), 4);
    }

    #[test]
    fn node_ext_set_single_entry_operations() {
        let mut set = NodeExtSet::new();
        assert_eq!(set.remove::<u8>(), None);
        assert_eq!(set.get_mut::<u8>(), None);

        assert_eq!(set.get_or_insert(1u8), &mut 1);
        assert_eq!(set.get_or_insert(9u8), &mut 1);
        *set.get_mut::<u8>().unwrap() = 5;
        assert_eq!(set.get::<u8>(), Some(&5));
        assert_eq!(set.remove::<u16>(), None);
        assert_eq!(set.remove::<u8>(), Some(5));
        assert!(set.is_empty());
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
