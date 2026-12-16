//! Compiled block rule dispatch tables keyed by leading non-space character.

use std::collections::HashMap;
use std::ops::Range;

use super::{BlockRule, BlockState};
use crate::document::NodeId;
#[cfg(debug_assertions)]
use crate::parser::debug::RuleDiagnostics;
use crate::parser::rule::RegisteredRule;

pub(crate) type BlockCheckFn = fn(&mut BlockState<'_>) -> Option<()>;
pub(crate) type BlockRunFn = fn(&mut BlockState<'_>) -> Option<(Option<NodeId>, usize)>;

#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockRuleFns {
    pub(crate) check: BlockCheckFn,
    pub(crate) run: BlockRunFn,
    pub(crate) markers: &'static [char],
    pub(crate) can_interrupt: bool,
}

impl BlockRuleFns {
    pub(super) fn of<T: BlockRule>() -> RegisteredRule<Self> {
        let fns = Self {
            check: T::check,
            run: T::run,
            markers: T::MARKERS,
            can_interrupt: T::CAN_INTERRUPT,
        };
        #[cfg(debug_assertions)]
        let fns = (std::any::type_name::<T>().into(), fns);
        fns
    }

    fn matches_marker(&self, marker: char) -> bool {
        self.markers.is_empty() || self.markers.contains(&marker)
    }
}

#[derive(Debug)]
struct MarkerTable<T> {
    slots: Vec<T>,
    wildcard: Range<usize>,
    ascii: Box<[Range<usize>; 128]>,
    unicode: HashMap<char, Range<usize>>,
}

impl<T: Copy> MarkerTable<T> {
    fn compile(
        entries: &[BlockRuleFns],
        include: impl Fn(usize, &BlockRuleFns) -> Option<T>,
    ) -> Self {
        let mut slots = Vec::new();
        let mut ascii_markers = [false; 128];
        let mut unicode = HashMap::new();

        for (index, entry) in entries.iter().enumerate() {
            let Some(slot) = include(index, entry) else {
                continue;
            };
            if entry.markers.is_empty() {
                slots.push(slot);
                continue;
            }
            for &marker in entry.markers {
                if marker.is_ascii() {
                    ascii_markers[marker as usize] = true;
                } else {
                    unicode.entry(marker).or_insert(0..0);
                }
            }
        }

        let wildcard = 0..slots.len();
        let mut ascii = Box::new(std::array::from_fn(|_| wildcard.clone()));
        let mut append_for = |marker: char| {
            let start = slots.len();
            for (index, entry) in entries.iter().enumerate() {
                if entry.matches_marker(marker)
                    && let Some(slot) = include(index, entry)
                {
                    slots.push(slot);
                }
            }
            start..slots.len()
        };

        for (byte, registered) in ascii_markers.into_iter().enumerate() {
            if registered {
                ascii[byte] = append_for(char::from(byte as u8));
            }
        }
        for (&marker, range) in &mut unicode {
            *range = append_for(marker);
        }

        Self {
            slots,
            wildcard,
            ascii,
            unicode,
        }
    }

    #[inline]
    fn candidates(&self, line: &str) -> &[T] {
        let range = match line.as_bytes().first().copied() {
            Some(byte) if byte < 128 => &self.ascii[usize::from(byte)],
            Some(_) if !self.unicode.is_empty() => self.unicode_range(line),
            _ => &self.wildcard,
        };
        &self.slots[range.clone()]
    }

    #[inline(never)]
    fn unicode_range(&self, line: &str) -> &Range<usize> {
        line.chars()
            .next()
            .and_then(|ch| self.unicode.get(&ch))
            .unwrap_or(&self.wildcard)
    }
}

/// Compiled block rule dispatch tables keyed by leading non-space character.
#[derive(Debug)]
pub(crate) struct BlockRuleSet {
    len: usize,
    #[cfg(debug_assertions)]
    diagnostics: RuleDiagnostics,
    run: MarkerTable<(usize, BlockRunFn)>,
    check: MarkerTable<(usize, BlockCheckFn)>,
}

impl BlockRuleSet {
    pub(crate) fn compile(entries: Vec<RegisteredRule<BlockRuleFns>>) -> Self {
        #[cfg(debug_assertions)]
        let (diagnostics, entries) = RuleDiagnostics::split(entries);

        let run = MarkerTable::compile(&entries, |index, entry| Some((index, entry.run)));
        let check = MarkerTable::compile(&entries, |index, entry| {
            entry.can_interrupt.then_some((index, entry.check))
        });

        Self {
            len: entries.len(),
            #[cfg(debug_assertions)]
            diagnostics,
            run,
            check,
        }
    }

    /// Display name of the rule at compiled index `index`.
    #[cfg(debug_assertions)]
    #[inline]
    pub(super) fn rule_name(&self, index: usize) -> &str {
        self.diagnostics.name(index)
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub(crate) fn run_candidates(&self, line: &str) -> &[(usize, BlockRunFn)] {
        self.run.candidates(line)
    }

    #[inline]
    pub(crate) fn check_candidates(&self, line: &str) -> &[(usize, BlockCheckFn)] {
        self.check.candidates(line)
    }
}
