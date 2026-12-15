//! Shared per-source scan caches, preflight tracking, and nesting cutoffs.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use super::InlineState;
use crate::common::extset::InlineRootExtSet;
use crate::parser::inline::helpers;

/// Lazily initialized scan cache and preflight flag shared across a root inline
/// session and its children.
#[derive(Clone, Default)]
pub(super) struct SharedScanSlot {
    preflight_seen: Cell<bool>,
    cache: OnceCell<Rc<RefCell<ScanLimitCache>>>,
}

impl SharedScanSlot {
    fn from_cache(cache: Rc<RefCell<ScanLimitCache>>) -> Self {
        Self {
            preflight_seen: Cell::new(true),
            cache: OnceCell::from(cache),
        }
    }
}

pub(super) type SharedScanCache<'a> = Cow<'a, SharedScanSlot>;

#[cold]
#[inline(never)]
fn new_scan_limit_cache() -> Rc<RefCell<ScanLimitCache>> {
    #[cfg(all(test, feature = "linkify"))]
    super::tests::scan_cache_counter::record_creation();
    Rc::new(RefCell::new(ScanLimitCache::default()))
}

/// Per-inline state shared by nested boundary scans.
///
/// Holds the link recognizer's pure result cache, source-wide raw-marker
/// indexes, and the nesting cutoffs that later probes must observe. The window
/// end is part of every cutoff key so a truncated subrange does not affect a
/// scan over a different range.
#[derive(Debug, Default)]
pub(in crate::parser::inline) struct ScanLimitCache {
    /// Recognition context for probes with containers disabled.
    container_probe: Option<Rc<RefCell<ScanLimitCache>>>,
    /// Whether an unterminated construct disabled source-wide scans.
    special_scan_disabled: bool,
    pub(in crate::parser::inline) link_scan: helpers::full_link::LinkScanCache,
    pub(in crate::parser::inline) pair_scan: helpers::paired_span::PairScanCache,
    link_close_positions: Option<Vec<usize>>,
    link_target_positions: Option<Vec<usize>>,
    pub(super) truncated: HashSet<(usize, usize)>,
    /// Extension caches shared by sessions over the same source.
    pub(super) ext: InlineRootExtSet,
}

impl ScanLimitCache {
    /// Whether a raw `]` exists in `start..end`. Built once per inline source.
    pub(in crate::parser::inline) fn has_link_close(
        &mut self,
        source: &str,
        start: usize,
        end: usize,
    ) -> bool {
        let positions = self
            .link_close_positions
            .get_or_insert_with(|| memchr::memchr_iter(b']', source.as_bytes()).collect());
        let next = positions.partition_point(|&pos| pos < start);
        positions.get(next).is_some_and(|&pos| pos < end)
    }

    /// Whether a raw `(` exists in `start..end`. Built once per inline source.
    pub(in crate::parser::inline) fn has_link_target(
        &mut self,
        source: &str,
        start: usize,
        end: usize,
    ) -> bool {
        let positions = self
            .link_target_positions
            .get_or_insert_with(|| memchr::memchr_iter(b'(', source.as_bytes()).collect());
        let next = positions.partition_point(|&pos| pos < start);
        positions.get(next).is_some_and(|&pos| pos < end)
    }
}

impl<'a> InlineState<'a> {
    /// Disable containers and switch to probe-scoped caches shared across
    /// pair probes.
    pub(in crate::parser::inline) fn suppress_containers_for_probe(&mut self) {
        if !self.suppression.inline_containers {
            let cache = self
                .scan_limit_cache()
                .borrow_mut()
                .container_probe
                .get_or_insert_with(new_scan_limit_cache)
                .clone();
            self.scan_limit_cache = Cow::Owned(SharedScanSlot::from_cache(cache));
            self.suppression.inline_containers = true;
        }
    }

    #[inline]
    pub(in crate::parser::inline) fn scan_limit_cache(&self) -> &Rc<RefCell<ScanLimitCache>> {
        self.scan_limit_cache
            .cache
            .get_or_init(new_scan_limit_cache)
    }

    #[inline]
    pub(in crate::parser::inline) fn scan_limit_cache_if_init(
        &self,
    ) -> Option<&Rc<RefCell<ScanLimitCache>>> {
        self.scan_limit_cache.cache.get()
    }

    /// Whether link preflight should scan directly with `memchr` instead of
    /// initializing the source-wide indexed cache. Marks the first preflight
    /// in the shared scan slot so repeated probes on long sources build the
    /// index once.
    #[inline]
    pub(in crate::parser::inline) fn try_direct_link_preflight(&self) -> bool {
        if self.scan_limit_cache.cache.get().is_some() {
            return false;
        }
        let first = !self.scan_limit_cache.preflight_seen.replace(true);
        first || self.src.len() <= 256
    }

    /// Whether a source-wide special scan has been abandoned.
    #[inline]
    pub(crate) fn special_scan_disabled(&self) -> bool {
        self.scan_limit_cache_if_init()
            .is_some_and(|cache| cache.borrow().special_scan_disabled)
    }

    /// Mark source-wide special scans as abandoned.
    pub(crate) fn disable_special_scan(&self) {
        self.scan_limit_cache().borrow_mut().special_scan_disabled = true;
    }
}
