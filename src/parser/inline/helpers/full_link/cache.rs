//! Shared recognition cache, boundary keys, and plain-bracket index for full links.

use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use super::config::InlineTargetFallback;
use super::reference::LinkTarget;
use crate::parser::inline::RuleSet;
use crate::parser::inline::state::LinkContext;

/// Fast non-cryptographic hasher for internal integer/tuple cache keys.
///
/// Only used for source-offset keys inside [`LinkScanCache`]; user-controlled
/// string maps keep `RandomState` for HashDoS protection.
#[derive(Default)]
pub(super) struct FxHasher {
    hash: u64,
}

impl FxHasher {
    const K: u64 = 0x517cc1b727220a95;

    #[inline]
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            let word = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
            self.add(word);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let word = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64;
            self.add(word);
            bytes = &bytes[4..];
        }
        for &byte in bytes {
            self.add(byte as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.add(i as u32 as u64);
    }
}

pub(super) type FastHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// Inherited and returned inline context tracked across link/label probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ProbeContext {
    pub(super) links: LinkContext,
    pub(super) special_scan_disabled: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Candidate {
    pub(super) label_start: usize,
    pub(super) label_end: usize,
    pub(super) end: usize,
    pub(super) target: LinkTarget,
}

#[derive(Debug, Clone)]
pub(super) struct Outcome {
    pub(super) candidate: Option<Candidate>,
    pub(super) ctx: ProbeContext,
}

impl Outcome {
    pub(super) fn fail(ctx: ProbeContext) -> Self {
        Self {
            candidate: None,
            ctx,
        }
    }

    pub(super) fn matched(candidate: Candidate, ctx: ProbeContext) -> Self {
        Self {
            candidate: Some(candidate),
            ctx,
        }
    }
}

/// Where a label probe ended.
#[derive(Debug, Clone, Copy)]
pub(super) enum LabelEnd {
    /// The label closed at this offset.
    Close(usize),
    /// A nested bracket link appeared where nested links are not allowed, so
    /// the label can only fail for an enclosing probe that forbids links.
    BlockedByLink,
    /// The label never closed, or the probe hit the nesting cutoff.
    Unclosed,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct LabelOutcome {
    pub(super) end: LabelEnd,
    pub(super) ctx: ProbeContext,
}

impl LabelOutcome {
    pub(super) fn closed(pos: usize, ctx: ProbeContext) -> Self {
        Self {
            end: LabelEnd::Close(pos),
            ctx,
        }
    }

    pub(super) fn unclosed(ctx: ProbeContext) -> Self {
        Self {
            end: LabelEnd::Unclosed,
            ctx,
        }
    }

    pub(super) fn blocked(ctx: ProbeContext) -> Self {
        Self {
            end: LabelEnd::BlockedByLink,
            ctx,
        }
    }

    pub(super) fn close(&self) -> Option<usize> {
        match self.end {
            LabelEnd::Close(pos) => Some(pos),
            LabelEnd::BlockedByLink | LabelEnd::Unclosed => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CandidateKey {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) enable_nested: bool,
    pub(super) fallback: InlineTargetFallback,
    pub(super) ctx: ProbeContext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct LabelKey {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) ctx: ProbeContext,
    pub(super) enable_nested: bool,
}

impl LabelKey {
    /// Key for the label body that starts directly after the `[` at `opener`.
    pub(super) fn after(opener: usize, end: usize, ctx: ProbeContext, enable_nested: bool) -> Self {
        Self {
            start: opener + 1,
            end,
            ctx,
            enable_nested,
        }
    }
}

/// A successful probe at a deeper nesting level also fits a shallower budget.
/// New source-wide cutoffs invalidate this implication, so retain the cutoff
/// epoch with the result. Keep only one depth per boundary instead of a result
/// for every overlapping nesting budget.
#[derive(Debug)]
pub(super) struct DepthCached<T> {
    depth: u32,
    epoch: usize,
    outcome: T,
}

#[derive(Debug)]
struct PlainBrackets {
    closes: FastHashMap<usize, (usize, usize)>,
    /// Opening brackets before any syntax other than literal text.
    leading_openers: Vec<usize>,
    /// Number of leading openers whose labels failed at a recorded cutoff.
    rejected_openers: usize,
    source_len: usize,
}

/// Recognition results and cutoff history shared over one inline source.
#[derive(Debug, Default)]
pub(crate) struct LinkScanCache {
    pub(super) candidates: FastHashMap<CandidateKey, DepthCached<Outcome>>,
    pub(super) labels: FastHashMap<LabelKey, DepthCached<LabelOutcome>>,
    /// Failed boundaries remain failed after a nesting cutoff, including in
    /// later, shallower probes. Share them across depths rather than keeping
    /// one overlapping failed scan for every nesting budget.
    pub(super) failed_labels: FastHashMap<LabelKey, LabelOutcome>,
    /// Earliest prefix that has already been scanned to the end of the source
    /// solely to preserve HTML side effects.
    forced_suffix_start: Option<usize>,
    plain_brackets: Option<PlainBrackets>,
    plain_brackets_ready: bool,
    /// Windows whose scan hit the nesting limit. markdown-it exposes this as a
    /// source-wide cutoff: a later, shallower probe over the same window still
    /// fails.
    cutoffs: BTreeSet<(usize, usize)>,
}

impl LinkScanCache {
    pub(super) fn candidate(&self, key: CandidateKey, depth: u32) -> Option<Outcome> {
        let cached = self.candidates.get(&key)?;
        (depth <= cached.depth && cached.epoch == self.cutoffs.len())
            .then(|| cached.outcome.clone())
    }

    pub(super) fn insert_candidate(&mut self, key: CandidateKey, depth: u32, outcome: Outcome) {
        self.candidates.insert(
            key,
            DepthCached {
                depth,
                epoch: self.cutoffs.len(),
                outcome,
            },
        );
    }

    pub(super) fn label(&self, key: LabelKey, depth: u32) -> Option<LabelOutcome> {
        if let Some(outcome) = self.failed_label(key) {
            return Some(outcome);
        }
        let cached = self.labels.get(&key)?;
        (depth <= cached.depth && cached.epoch == self.cutoffs.len()).then_some(cached.outcome)
    }

    pub(super) fn insert_label(&mut self, key: LabelKey, depth: u32, outcome: LabelOutcome) {
        if outcome.close().is_none() {
            self.failed_labels.insert(key, outcome);
        } else {
            self.labels.insert(
                key,
                DepthCached {
                    depth,
                    epoch: self.cutoffs.len(),
                    outcome,
                },
            );
        }
    }

    pub(super) fn failed_label(&self, key: LabelKey) -> Option<LabelOutcome> {
        self.failed_labels.get(&key).copied().or_else(|| {
            let plain = self.plain_brackets.as_ref()?;
            let last = *plain
                .leading_openers
                .get(plain.rejected_openers.checked_sub(1)?)?;
            (!key.enable_nested
                && key.ctx.links == LinkContext::default()
                && !key.ctx.special_scan_disabled
                && key.end == plain.source_len
                && (plain.leading_openers[0] + 1..=last + 1).contains(&key.start))
            .then_some(LabelOutcome::unclosed(ProbeContext {
                links: LinkContext::default(),
                special_scan_disabled: false,
            }))
        })
    }

    /// A run of literal text and opening brackets descends exactly once per
    /// opener. Record the first body that exceeds the budget, together with
    /// the enclosing failures, without starting a probe session per opener.
    pub(super) fn reject_leading_openers(&mut self, start: usize, budget: usize) -> bool {
        let Some(plain) = self.plain_brackets.as_mut() else {
            return false;
        };
        let openers = &plain.leading_openers;
        let rejected = plain.rejected_openers;
        if rejected > 0 && start <= openers[rejected - 1] {
            return true;
        }
        if openers.get(rejected) != Some(&start)
            || plain.closes.is_empty()
            || !self.failed_labels.is_empty()
            || self.cutoffs.last().is_some_and(|&(pos, _)| pos > start)
        {
            return false;
        }
        let Some(cutoff_index) = rejected.checked_add(budget) else {
            return false;
        };
        // Keep another opener after the cutoff so its body cannot be empty.
        if cutoff_index >= openers.len().saturating_sub(1) {
            return false;
        }
        let cutoff = openers[cutoff_index] + 1;
        let end = plain.source_len;
        plain.rejected_openers = cutoff_index + 1;
        self.insert_cutoff(cutoff, end);
        true
    }

    pub(super) fn cutoff(&self, start: usize, end: usize) -> bool {
        self.cutoffs.contains(&(start, end))
    }

    pub(super) fn insert_cutoff(&mut self, start: usize, end: usize) {
        self.cutoffs.insert((start, end));
    }

    pub(super) fn cutoff_before(&self, start: usize, end: usize, limit: usize) -> bool {
        self.cutoffs
            .range((start, usize::MIN)..(limit, usize::MAX))
            .next()
            .is_some_and(|&(_, cutoff_end)| end <= cutoff_end)
    }

    /// `None` when the source is not eligible for the plain fast path.
    pub(super) fn plain_close(
        &mut self,
        source: &str,
        rules: &RuleSet,
        start: usize,
    ) -> Option<Option<(usize, usize)>> {
        if !self.plain_brackets_ready {
            self.plain_brackets_ready = true;
            if plain_source_supported(source, rules) {
                self.plain_brackets = Some(build_plain_brackets(source, rules));
            }
        }
        self.plain_brackets
            .as_ref()
            .map(|plain| plain.closes.get(&start).copied())
    }

    pub(super) fn forced_suffix_scanned(&mut self, start: usize) -> bool {
        match self.forced_suffix_start {
            Some(previous) if previous <= start => true,
            Some(previous) => {
                self.forced_suffix_start = Some(start.min(previous));
                false
            }
            None => {
                self.forced_suffix_start = Some(start);
                false
            }
        }
    }
}

fn build_plain_brackets(source: &str, rules: &RuleSet) -> PlainBrackets {
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    let mut closes = FastHashMap::default();
    for (index, byte) in source.bytes().enumerate() {
        match byte {
            b'[' => {
                let depth = open.len() + 1;
                open.push((index, depth, depth));
            }
            b']' => {
                if let Some((open_index, depth, max_depth)) = open.pop() {
                    closes.insert(open_index, (index, max_depth - depth + 1));
                    if let Some(parent) = open.last_mut() {
                        parent.2 = parent.2.max(max_depth);
                    }
                }
            }
            _ => {}
        }
    }
    // Save the positions only where avoiding probe sessions can
    // offset building another index.
    let leading_openers = if source.len() >= 512 && !rules.has_opaque_wildcard() {
        source
            .bytes()
            .enumerate()
            .take_while(|&(_, byte)| byte == b'[' || byte.is_ascii_alphanumeric())
            .filter_map(|(pos, byte)| (byte == b'[').then_some(pos))
            .collect()
    } else {
        Vec::new()
    };
    PlainBrackets {
        closes,
        leading_openers,
        rejected_openers: 0,
        source_len: source.len(),
    }
}

/// Whether the source only contains syntax the raw bracket index can model.
///
/// No TypeId allowlist is involved: a plain window must contain no marker that
/// any registered non-text rule could consume, and at most the text rule may
/// use the wildcard marker.
pub(super) fn plain_source_supported(source: &str, rules: &RuleSet) -> bool {
    let bytes = source.as_bytes();
    let is_plain = |byte: u8| {
        byte.is_ascii_alphanumeric() || byte.is_ascii_whitespace() || b"[]!()".contains(&byte)
    };
    if !bytes.iter().all(|&byte| is_plain(byte)) {
        return false;
    }
    if rules.wildcard_count() > 1 {
        return false;
    }

    // `is_plain` already restricts the source to ASCII, so non-ASCII markers
    // cannot occur here. Only `[`, `]` and `!` may have registered rules.
    if bytes.iter().any(|&byte| {
        let marker = char::from(byte);
        !matches!(marker, '[' | ']' | '!') && rules.has_marker(marker)
    }) {
        return false;
    }

    let mut depth = 0usize;
    for &byte in bytes {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'[' | b']' | b'!' if depth != 0 => return false,
            _ => {}
        }
    }
    true
}
