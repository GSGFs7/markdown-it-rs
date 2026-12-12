use std::fmt;
use std::sync::Arc;

use crate::document::{Document, NodeId};

pub(crate) type NodeFactory = Arc<dyn Fn(&mut Document) -> NodeId + Send + Sync>;
type NodeIdFn = fn(&mut Document) -> NodeId;

#[derive(Clone)]
pub(super) enum PairFactory {
    Static(NodeIdFn),
    Captured(NodeFactory),
}

impl PairFactory {
    pub(super) fn create(&self, document: &mut Document) -> NodeId {
        match self {
            Self::Static(f) => f(document),
            Self::Captured(f) => f(document),
        }
    }
}

impl fmt::Debug for PairFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Static(_) => "Static",
            Self::Captured(_) => "Captured",
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct PairConfig<const MARKER: char> {
    can_split_word: Option<bool>,
    pub(super) fns: [Option<PairFactory>; 3],
}

impl<const MARKER: char> PairConfig<MARKER> {
    pub(super) fn is_static(&self, index: usize) -> bool {
        matches!(self.fns[index], Some(PairFactory::Static(_)))
    }

    pub(super) fn registration(&self) -> PairRegistration {
        PairRegistration {
            can_split_word: self.can_split_word,
            occupied: self
                .fns
                .iter()
                .enumerate()
                .fold(0, |mask, (index, f)| mask | ((f.is_some() as u8) << index)),
        }
    }

    /// Install a factory for `index`, returning `true` if this marker needs a scanner rule.
    pub(super) fn install(
        &mut self,
        index: usize,
        can_split_word: bool,
        factory: PairFactory,
    ) -> bool {
        let needs_scanner = self.can_split_word.is_none();
        self.can_split_word = Some(can_split_word);
        self.fns[index] = Some(factory);
        needs_scanner
    }
}

/// Snapshot of current registrations, used to validate a batch before installing rules.
#[derive(Debug, Default)]
pub(crate) struct PairRegistration {
    can_split_word: Option<bool>,
    occupied: u8,
}

impl PairRegistration {
    pub(super) fn release(&mut self, index: usize) {
        self.occupied &= !(1 << index);
    }

    pub(crate) fn claim(&mut self, marker: char, length: u8, split: bool) {
        assert!(
            (1..=3).contains(&length),
            "emph_pair marker length must be 1, 2 or 3"
        );

        if let Some(existing) = self.can_split_word {
            assert_eq!(
                existing, split,
                "inline pairs using marker {marker:?}: can_split_word must agree"
            );
        }

        let bit = 1 << (length - 1);
        assert!(
            self.occupied & bit == 0,
            "inline pair marker {marker:?} length {length} is already registered"
        );

        self.can_split_word = Some(split);
        self.occupied |= bit;
    }
}
