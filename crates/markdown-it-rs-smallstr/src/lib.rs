//! Minimal 2-state inline/heap UTF-8 string (`24 B` on 64-bit, `12 B` on 32-bit).
//!
//! Layout invariant:
//! - A heap-allocated `String` always has `len <= isize::MAX`, so the most
//!   significant bit of `len` is guaranteed to be `0`.
//! - Inline strings set the tag byte's most significant bit to `1`
//!   (`0x80 | len`, with `len <= INLINE_CAP`).
//! - Therefore `from_string(String)` is a zero-branch, zero-allocation move,
//!   and `as_str()` / `Drop` need only a single sign-bit test on the tag byte.

use std::fmt;
use std::mem::{ManuallyDrop, size_of};
use std::ops::{Deref, RangeBounds};

/// Maximum UTF-8 byte length stored inline without heap allocation
/// (`23` bytes on 64-bit targets, `11` bytes on 32-bit targets).
pub const INLINE_CAP: usize = 3 * size_of::<usize>() - 1;

const INLINE_FLAG: u8 = 0x80;
const INLINE_LEN_MASK: u8 = 0x7f;

#[cfg(target_endian = "little")]
#[repr(C)]
#[derive(Clone, Copy)]
struct HeapRepr {
    ptr: *mut u8,
    cap: usize,
    len: usize,
}

#[cfg(target_endian = "big")]
#[repr(C)]
#[derive(Clone, Copy)]
struct HeapRepr {
    len: usize,
    ptr: *mut u8,
    cap: usize,
}

#[cfg(target_endian = "little")]
#[repr(C)]
#[derive(Clone, Copy)]
struct InlineRepr {
    buf: [u8; INLINE_CAP],
    tag: u8,
}

#[cfg(target_endian = "big")]
#[repr(C)]
#[derive(Clone, Copy)]
struct InlineRepr {
    tag: u8,
    buf: [u8; INLINE_CAP],
}

#[repr(C)]
union Repr {
    inline: InlineRepr,
    heap: HeapRepr,
}

impl Repr {
    #[inline]
    fn from_string(s: String) -> Self {
        // Vec::as_mut_ptr covers the full allocation, including spare capacity.
        // Going through str would only cover the initialized prefix.
        let mut s = ManuallyDrop::new(s.into_bytes());
        let len = s.len();
        let cap = s.capacity();
        let ptr = s.as_mut_ptr();
        Self {
            heap: HeapRepr { ptr, cap, len },
        }
    }
}

// Compile-time layout assertions.
const _: () = {
    assert!(size_of::<Repr>() == size_of::<String>());
    assert!(size_of::<InlineRepr>() == size_of::<HeapRepr>());
    assert!(INLINE_CAP <= INLINE_LEN_MASK as usize);
};

/// A 2-state UTF-8 string storing up to `INLINE_CAP` bytes inline and
/// delegating longer or grown strings directly to `std::string::String`.
pub struct SmallStr {
    repr: Repr,
}

// SAFETY: `SmallStr` owns either inline bytes or a `String`'s heap allocation,
// matching `String`'s `Send + Sync` guarantees.
unsafe impl Send for SmallStr {}
unsafe impl Sync for SmallStr {}

impl SmallStr {
    /// Creates an empty inline `SmallStr` without allocating.
    #[inline]
    pub const fn new() -> Self {
        Self {
            repr: Repr {
                inline: InlineRepr {
                    buf: [0; INLINE_CAP],
                    tag: INLINE_FLAG,
                },
            },
        }
    }

    /// Creates a `SmallStr` from a string slice, storing it inline if
    /// `s.len() <= INLINE_CAP`.
    #[inline]
    pub fn from_str_slice(s: &str) -> Self {
        if s.len() <= INLINE_CAP {
            let mut buf = [0u8; INLINE_CAP];
            // A single scalar or escape is common. Use fixed-width stores for
            // these tiny inputs instead of a variable-length copy.
            match s.as_bytes() {
                [a] => buf[0] = *a,
                [a, b] => buf[..2].copy_from_slice(&[*a, *b]),
                [a, b, c] => buf[..4].copy_from_slice(&[*a, *b, *c, 0]),
                [a, b, c, d] => buf[..4].copy_from_slice(&[*a, *b, *c, *d]),
                bytes => buf[..bytes.len()].copy_from_slice(bytes),
            }
            Self {
                repr: Repr {
                    inline: InlineRepr {
                        buf,
                        tag: INLINE_FLAG | (s.len() as u8),
                    },
                },
            }
        } else {
            Self::from_string(s.to_owned())
        }
    }

    /// Moves an owned `String` directly into `SmallStr` with zero allocation
    /// and zero branching.
    #[inline]
    pub fn from_string(s: String) -> Self {
        Self {
            repr: Repr::from_string(s),
        }
    }

    /// Creates an empty `SmallStr` with at least `capacity` bytes of space.
    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        if capacity <= INLINE_CAP {
            Self::new()
        } else {
            Self::from_string(String::with_capacity(capacity))
        }
    }

    #[inline]
    fn is_inline(&self) -> bool {
        // SAFETY: `tag` occupies the same byte offset as the MSB of `HeapRepr::len`,
        // which is always initialized in both variants.
        (unsafe { self.repr.inline.tag } & INLINE_FLAG) != 0
    }

    /// Returns the length in bytes.
    #[inline]
    pub fn len(&self) -> usize {
        if self.is_inline() {
            // SAFETY: `is_inline()` is true.
            (unsafe { self.repr.inline.tag } & INLINE_LEN_MASK) as usize
        } else {
            // SAFETY: `!is_inline()` means `heap` is the active variant.
            unsafe { self.repr.heap.len }
        }
    }

    /// Returns `true` if the string has length zero.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Borrows the UTF-8 string slice.
    #[inline]
    pub fn as_str(&self) -> &str {
        if self.is_inline() {
            // SAFETY: `is_inline()` guarantees `buf[..len]` holds valid UTF-8 written
            // exclusively from valid `&str` / `char` inputs.
            unsafe {
                let len = (self.repr.inline.tag & INLINE_LEN_MASK) as usize;
                let bytes = self.repr.inline.buf.get_unchecked(..len);
                std::str::from_utf8_unchecked(bytes)
            }
        } else {
            // SAFETY: `!is_inline()` guarantees `heap` holds the raw parts of a valid `String`.
            unsafe {
                let heap = self.repr.heap;
                let bytes = std::slice::from_raw_parts(heap.ptr, heap.len);
                std::str::from_utf8_unchecked(bytes)
            }
        }
    }

    /// Ensures the string has room for `additional` more bytes.
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        if self.is_inline() {
            let len = self.len();
            if len.saturating_add(additional) > INLINE_CAP {
                self.promote_to_heap(additional);
            }
        } else {
            // SAFETY: the heap variant is active. Skip the ownership transfer
            // when the allocation already has enough spare capacity.
            let heap = unsafe { self.repr.heap };
            if additional <= heap.cap - heap.len {
                return;
            }
            self.with_heap_string(|s| s.reserve(additional));
        }
    }

    /// Appends a string slice.
    #[inline]
    pub fn push_str(&mut self, s: &str) {
        if self.is_inline() {
            let len = self.len();
            let new_len = len + s.len();
            if new_len <= INLINE_CAP {
                // SAFETY: the inline variant is active and the appended slice is UTF-8.
                let inline = unsafe { &mut self.repr.inline };
                inline.buf[len..new_len].copy_from_slice(s.as_bytes());
                inline.tag = INLINE_FLAG | (new_len as u8);
                return;
            }
            self.promote_to_heap(s.len());
        }
        self.with_heap_string(|buf| buf.push_str(s));
    }

    /// Appends a single `char`.
    #[inline]
    pub fn push(&mut self, ch: char) {
        let mut encoded = [0u8; 4];
        self.push_str(ch.encode_utf8(&mut encoded));
    }

    /// Replaces the specified byte range with `replace_with`.
    pub fn replace_range<R>(&mut self, range: R, replace_with: &str)
    where
        R: RangeBounds<usize>,
    {
        if !self.is_inline() {
            self.with_heap_string(|s| s.replace_range(range, replace_with));
            return;
        }
        use std::ops::Bound::{Excluded, Included, Unbounded};
        let start = match range.start_bound() {
            Included(&n) => n,
            Excluded(&n) => n.checked_add(1).expect("range start overflow"),
            Unbounded => 0,
        };
        let old = self.as_str();
        let end = match range.end_bound() {
            Included(&n) => n.checked_add(1).expect("range end overflow"),
            Excluded(&n) => n,
            Unbounded => old.len(),
        };
        // Check order, bounds and both UTF-8 boundaries before changing self.
        let removed = old[start..end].len();
        let len = old.len();
        let total = len - removed + replace_with.len();
        if total <= INLINE_CAP {
            // SAFETY: inline is active. Both ranges are valid UTF-8 boundaries,
            // and prefix + replacement + suffix fits in the inline buffer.
            let inline = unsafe { &mut self.repr.inline };
            let dst = start + replace_with.len();
            inline.buf.copy_within(end..len, dst);
            inline.buf[start..dst].copy_from_slice(replace_with.as_bytes());
            inline.tag = INLINE_FLAG | total as u8;
        } else {
            let mut out = String::with_capacity(total);
            out.push_str(&old[..start]);
            out.push_str(replace_with);
            out.push_str(&old[end..]);
            *self = Self::from_string(out);
        }
    }

    #[cold]
    #[inline(never)]
    fn promote_to_heap(&mut self, additional: usize) {
        let cur = self.as_str();
        let mut owned = String::with_capacity(cur.len().saturating_add(additional));
        owned.push_str(cur);
        // Inline variant needs no drop; overwrite directly with heap variant.
        self.repr = Repr::from_string(owned);
    }

    #[inline]
    fn with_heap_string<R>(&mut self, f: impl FnOnce(&mut String) -> R) -> R {
        // Restore the current raw parts even when a bounds check or reserve panics.
        struct HeapEdit<'a> {
            slot: &'a mut Repr,
            value: String,
        }
        impl Drop for HeapEdit<'_> {
            fn drop(&mut self) {
                *self.slot = Repr::from_string(std::mem::take(&mut self.value));
            }
        }

        debug_assert!(!self.is_inline());
        // SAFETY: the heap variant owns these raw parts. The guard exclusively
        // borrows the slot until it transfers ownership back, including on unwind.
        let mut edit = unsafe {
            let heap = self.repr.heap;
            HeapEdit {
                slot: &mut self.repr,
                value: String::from_raw_parts(heap.ptr, heap.len, heap.cap),
            }
        };
        f(&mut edit.value)
    }
}

impl Default for SmallStr {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SmallStr {
    #[inline]
    fn drop(&mut self) {
        if !self.is_inline() {
            // SAFETY: `!is_inline()` guarantees `self.repr.heap` holds the raw parts of a `String`.
            unsafe {
                let heap = self.repr.heap;
                drop(String::from_raw_parts(heap.ptr, heap.len, heap.cap));
            }
        }
    }
}

impl Deref for SmallStr {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for SmallStr {
    #[inline]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for SmallStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for SmallStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl PartialEq for SmallStr {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for SmallStr {}

impl PartialEq<str> for SmallStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for SmallStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl From<String> for SmallStr {
    #[inline]
    fn from(s: String) -> Self {
        Self::from_string(s)
    }
}

impl From<&str> for SmallStr {
    #[inline]
    fn from(s: &str) -> Self {
        Self::from_str_slice(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_push_at_inline_limit() {
        for len in INLINE_CAP - 1..=INLINE_CAP + 1 {
            let mut expected = "a".repeat(len - '🦀'.len_utf8());
            let mut value = SmallStr::from_str_slice(&expected);
            expected.push('🦀');
            value.push('🦀');
            assert_eq!(value.is_inline(), len <= INLINE_CAP);
            assert_eq!(value.as_str(), expected);
        }
    }

    #[test]
    fn with_capacity_at_inline_limit() {
        for capacity in [0, INLINE_CAP, INLINE_CAP + 1] {
            let value = SmallStr::with_capacity(capacity);
            assert!(value.is_empty());
            assert_eq!(value.is_inline(), capacity <= INLINE_CAP);
            if !value.is_inline() {
                assert!(heap_capacity(&value) >= capacity);
            }
        }
    }

    fn heap_capacity(value: &SmallStr) -> usize {
        assert!(!value.is_inline());
        // SAFETY: the tag check above confirms the heap variant is active.
        unsafe { value.repr.heap.cap }
    }

    #[test]
    fn reserve_promotes_only_beyond_inline_limit() {
        let mut value = SmallStr::from_str_slice("雪");
        let remaining = INLINE_CAP - value.len();
        value.reserve(remaining);
        assert!(value.is_inline());
        assert_eq!(value.as_str(), "雪");

        value.reserve(remaining + 1);
        assert!(heap_capacity(&value) > INLINE_CAP);
        assert_eq!(value.as_str(), "雪");
        let ptr = value.as_str().as_ptr();
        let suffix = "a".repeat(remaining + 1);
        value.push_str(&suffix);
        assert_eq!(value.as_str(), format!("雪{suffix}"));
        assert_eq!(value.as_str().as_ptr(), ptr);
    }

    #[test]
    fn reserve_reuses_then_grows_heap_buffer() {
        let mut value = SmallStr::with_capacity(INLINE_CAP + 1);
        value.push('雪');
        let capacity = heap_capacity(&value);
        let spare = capacity - value.len();
        let ptr = value.as_str().as_ptr();
        value.reserve(spare);
        assert_eq!(heap_capacity(&value), capacity);
        assert_eq!(value.as_str().as_ptr(), ptr);

        value.reserve(spare + 1);
        assert!(heap_capacity(&value) > capacity);
        assert_eq!(value.as_str(), "雪");
        value.push('🦀');
        assert_eq!(value.as_str(), "雪🦀");
    }

    #[test]
    fn reuse_spare_capacity_after_transfer() {
        let mut owned = String::with_capacity(64);
        owned.push('雪');
        let ptr = owned.as_ptr();
        let mut value = SmallStr::from_string(owned);
        value.push_str("🦀");
        assert_eq!(value.as_str(), "雪🦀");
        assert_eq!(value.as_str().as_ptr(), ptr);
    }

    #[test]
    fn share_then_move_across_threads() {
        let owned = String::from("雪");
        let ptr = owned.as_ptr();
        let heap = SmallStr::from_string(owned);
        assert_eq!(heap.as_str().as_ptr(), ptr);
        for value in [SmallStr::from_str_slice("雪"), heap] {
            std::thread::scope(|scope| {
                scope.spawn(|| assert_eq!(value.as_str(), "雪"));
                assert_eq!(value.as_str(), "雪");
            });
            std::thread::spawn(move || {
                let mut value = value;
                value.push('🦀');
                assert_eq!(value.as_str(), "雪🦀");
            })
            .join()
            .unwrap();
        }
    }

    #[test]
    fn mixed_edits_match_string() {
        // Fixed seed keeps failures reproducible on both pointer widths.
        let mut seed = 42u32;
        let mut pick = |count| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % count
        };
        for len in 0..=INLINE_CAP {
            let mut expected = "a".repeat(len);
            let mut value = SmallStr::from_str_slice(&expected);
            for _ in 0..32 {
                let text = ["", "x", "雪", "🦀"][pick(4)];
                if pick(2) == 0 {
                    expected.push_str(text);
                    value.push_str(text);
                } else {
                    let mut boundary = || {
                        let mut i = pick(expected.len() + 1);
                        while !expected.is_char_boundary(i) {
                            i -= 1;
                        }
                        i
                    };
                    let (a, b) = (boundary(), boundary());
                    let range = a.min(b)..a.max(b);
                    expected.replace_range(range.clone(), text);
                    value.replace_range(range, text);
                }
                assert_eq!(value.as_str(), expected);
            }
        }
    }

    #[test]
    fn inline_and_heap_roundtrip() {
        let empty = SmallStr::new();
        assert_eq!(empty.as_str(), "");
        assert!(empty.is_empty());

        let exact = "a".repeat(INLINE_CAP);
        let s = SmallStr::from_str_slice(&exact);
        assert!(s.is_inline());
        assert_eq!(s.as_str(), exact);

        let over = "b".repeat(INLINE_CAP + 1);
        let s = SmallStr::from_str_slice(&over);
        assert!(!s.is_inline());
        assert_eq!(s.as_str(), over);
    }

    #[test]
    fn push_and_promote() {
        let mut s = SmallStr::from_str_slice("hello");
        assert!(s.is_inline());
        s.push(' ');
        s.push_str("world!");
        assert_eq!(s.is_inline(), "hello world!".len() <= INLINE_CAP);
        assert_eq!(s.as_str(), "hello world!");

        s.push_str(" and much more text to exceed inline capacity");
        assert!(!s.is_inline());
        assert_eq!(
            s.as_str(),
            "hello world! and much more text to exceed inline capacity"
        );
    }

    #[test]
    fn replace_range_inline_and_heap() {
        let mut s = SmallStr::from_str_slice("abc 雪 def");
        s.replace_range(4..7, "🦀");
        assert_eq!(s.as_str(), "abc 🦀 def");

        let mut big = SmallStr::from_string("012345678901234567890123456789".to_owned());
        big.replace_range(5..10, "X");
        assert_eq!(big.as_str(), "01234X01234567890123456789");
    }

    #[test]
    fn empty_owned_string_moves_cleanly() {
        let s = SmallStr::from_string(String::new());
        assert!(!s.is_inline());
        assert_eq!(s.as_str(), "");
        assert!(s.is_empty());
    }

    #[test]
    fn replace_range_preserves_content_on_invalid_boundary() {
        for mut value in [
            SmallStr::from_str_slice("雪abc"),
            SmallStr::from_string("雪abc".to_owned()),
        ] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                value.replace_range(1..2, "!");
            }));
            assert!(result.is_err());
            assert_eq!(value.as_str(), "雪abc");
        }
    }

    #[test]
    fn replace_range_bounds_and_promotion() {
        let mut value = SmallStr::from_str_slice("雪abc");
        value.replace_range(..=2, "x");
        value.replace_range(1.., "🦀");
        assert_eq!(value.as_str(), "x🦀");
        assert!(value.is_inline());
        value.replace_range(.., &"a".repeat(INLINE_CAP));
        assert!(value.is_inline());
        value.replace_range(INLINE_CAP.., "b");
        assert!(!value.is_inline());
        assert_eq!(value.len(), INLINE_CAP + 1);
    }

    #[test]
    fn overflowing_reserve_preserves_content() {
        let mut value = SmallStr::from_string("original".to_owned());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            value.reserve(usize::MAX);
        }));
        assert!(result.is_err());
        assert_eq!(value.as_str(), "original");
    }

    #[test]
    fn heap_edit_restores_reallocated_buffer_on_unwind() {
        let mut value = SmallStr::from_string(String::new());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            value.with_heap_string(|s| {
                s.push('雪');
                panic!("after allocation");
            });
        }));
        assert!(result.is_err());
        value.push('!');
        assert_eq!(value.as_str(), "雪!");
    }

    #[test]
    fn edits_match_string_across_inline_boundary() {
        for n in 0..=INLINE_CAP + 1 {
            let source = format!("{}雪🦀", "a".repeat(n));
            let boundaries = source.char_indices().map(|(i, _)| i).chain([source.len()]);
            for start in boundaries.clone() {
                for end in boundaries.clone().filter(|&i| i >= start) {
                    for replacement in ["", "z", "🦀", "雪☃"] {
                        let mut expected = source.clone();
                        expected.replace_range(start..end, replacement);
                        let mut value = SmallStr::from_str_slice(&source);
                        value.replace_range(start..end, replacement);
                        assert_eq!(value.as_str(), expected);
                    }
                }
            }
        }
    }
}
