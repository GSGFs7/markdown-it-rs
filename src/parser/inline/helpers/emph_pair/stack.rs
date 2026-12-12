use std::collections::HashMap;

use crate::document::Text;

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingDelimiter {
    pub(super) node_pos: usize,
    pub(super) marker: char,
    pub(super) length: usize,
    pub(super) remaining: usize,
    pub(super) open: bool,
    pub(super) close: bool,
    #[cfg(feature = "sourcemap")]
    pub(super) srcmap: Option<crate::common::sourcemap::SourcePos>,
}

impl PendingDelimiter {
    pub(super) fn append_to(&self, content: &mut smallstr::SmallStr) {
        content.reserve(self.remaining * self.marker.len_utf8());
        for _ in 0..self.remaining {
            content.push(self.marker);
        }
    }

    pub(super) fn into_text(self) -> Text {
        let mut content =
            smallstr::SmallStr::with_capacity(self.remaining * self.marker.len_utf8());
        for _ in 0..self.remaining {
            content.push(self.marker);
        }
        Text::from_small(content)
    }
}

/// Off-AST emphasis delimiter stack for one inline session.
///
/// Most emphasis runs are non-nested (depth <= 1), so inlining 0/1 entries
/// avoids heap allocations while keeping all temporary delimiters out of the AST.
#[derive(Debug, Default)]
pub(in crate::parser::inline) struct PendingDelimiters(PendingDelimitersInner);

#[derive(Debug, Default)]
enum PendingDelimitersInner {
    #[default]
    Empty,
    One(PendingDelimiter),
    Many(Vec<PendingDelimiter>),
}

impl PendingDelimiters {
    #[inline]
    pub(in crate::parser::inline) const fn new() -> Self {
        Self(PendingDelimitersInner::Empty)
    }

    #[inline]
    pub(in crate::parser::inline) fn len(&self) -> usize {
        match &self.0 {
            PendingDelimitersInner::Empty => 0,
            PendingDelimitersInner::One(_) => 1,
            PendingDelimitersInner::Many(many) => many.len(),
        }
    }

    #[inline]
    pub(in crate::parser::inline) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub(super) fn as_slice(&self) -> &[PendingDelimiter] {
        match &self.0 {
            PendingDelimitersInner::Empty => &[],
            PendingDelimitersInner::One(one) => std::slice::from_ref(one),
            PendingDelimitersInner::Many(many) => many,
        }
    }

    #[inline]
    pub(super) fn as_mut_slice(&mut self) -> &mut [PendingDelimiter] {
        match &mut self.0 {
            PendingDelimitersInner::Empty => &mut [],
            PendingDelimitersInner::One(one) => std::slice::from_mut(one),
            PendingDelimitersInner::Many(many) => many,
        }
    }

    #[inline]
    pub(super) fn push(&mut self, delimiter: PendingDelimiter) {
        match &mut self.0 {
            PendingDelimitersInner::Empty => self.0 = PendingDelimitersInner::One(delimiter),
            PendingDelimitersInner::One(first) => {
                let mut vec = Vec::with_capacity(4);
                vec.push(*first);
                vec.push(delimiter);
                self.0 = PendingDelimitersInner::Many(vec);
            }
            PendingDelimitersInner::Many(many) => many.push(delimiter),
        }
    }

    #[inline]
    pub(super) fn pop(&mut self) -> Option<PendingDelimiter> {
        match &mut self.0 {
            PendingDelimitersInner::Empty => None,
            PendingDelimitersInner::One(one) => {
                let one = *one;
                self.0 = PendingDelimitersInner::Empty;
                Some(one)
            }
            PendingDelimitersInner::Many(many) => many.pop(),
        }
    }

    #[inline]
    pub(super) fn split_off(&mut self, at: usize) -> Self {
        let tail = match &mut self.0 {
            PendingDelimitersInner::Empty => {
                debug_assert_eq!(at, 0);
                PendingDelimitersInner::Empty
            }
            PendingDelimitersInner::One(one) => match at {
                0 => {
                    let one = *one;
                    self.0 = PendingDelimitersInner::Empty;
                    PendingDelimitersInner::One(one)
                }
                1 => PendingDelimitersInner::Empty,
                _ => unreachable!("delimiter split index out of bounds"),
            },
            PendingDelimitersInner::Many(many) => match many.len() - at {
                0 => PendingDelimitersInner::Empty,
                1 => PendingDelimitersInner::One(many.pop().unwrap()),
                _ => PendingDelimitersInner::Many(many.split_off(at)),
            },
        };
        Self(tail)
    }
}

/// Cached lower search bounds, indexed by marker and
/// `(closer.open as usize) * 3 + length_class`.
///
/// Values are indices into `InlineState.delimiters` and must be clamped when
/// earlier delimiters are removed.
#[derive(Debug, Default)]
pub(super) struct OpenersBottom(HashMap<char, [usize; 6]>);

impl OpenersBottom {
    pub(super) fn get(&self, marker: char, parameter: usize) -> usize {
        self.0.get(&marker).map_or(0, |bounds| bounds[parameter])
    }

    pub(super) fn set(&mut self, marker: char, parameter: usize, value: usize) {
        self.0.entry(marker).or_default()[parameter] = value;
    }

    /// Clamp bounds after delimiters at or past `removal_index` were removed.
    pub(super) fn rebase_after_removal(&mut self, removal_index: usize) {
        for bound in self.0.values_mut().flatten() {
            *bound = (*bound).min(removal_index);
        }
    }
}
