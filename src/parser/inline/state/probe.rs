//! Boundary probing and token-skipping loops for [`InlineState`].

use super::InlineState;
use crate::common::stack;
use crate::parser::inline::InlineRuleFns;

impl<'a> InlineState<'a> {
    /// Advance over one checked span without emitting nodes and without
    /// consulting any scan cache or truncation history.
    ///
    /// Link label scanning uses this on an isolated child state. Bracket link
    /// rules decline to match while `suppression.bracket_links` is set, so the
    /// link scanner owns nested link/image decisions instead of recursing
    /// through the normal dispatcher.
    pub(in crate::parser::inline) fn probe_token(&mut self) -> Option<usize> {
        self.probe_token_inner(None, |source| source.len())
    }

    /// Like [`probe_token`](Self::probe_token), but bounds literal-text scans to
    /// `max_literal_len` bytes of [`remaining`](Self::remaining) so bytes past
    /// the limit are never re-scanned; opaque constructs still see the full
    /// window.
    pub(in crate::parser::inline) fn probe_token_with_literal_limit(
        &mut self,
        max_literal_len: usize,
    ) -> Option<usize> {
        let limit = self.pos.saturating_add(max_literal_len).min(self.pos_max);
        debug_assert!(self.src.is_char_boundary(limit));
        self.probe_token_inner(Some(limit), |source| source.len())
    }

    /// Like [`probe_token`](Self::probe_token), but stops literal text at the
    /// offset returned by `literal_length`; opaque rules keep their full span.
    pub(in crate::parser::inline) fn probe_token_until(
        &mut self,
        literal_length: impl FnOnce(&str) -> usize,
    ) -> Option<usize> {
        self.probe_token_inner(None, literal_length)
    }

    #[inline]
    fn probe_token_inner(
        &mut self,
        literal_max: Option<usize>,
        literal_length: impl FnOnce(&str) -> usize,
    ) -> Option<usize> {
        if self.pos == self.pos_max {
            return None;
        }

        let marker = self.remaining().chars().next().unwrap();
        let ruleset = self.ruleset;
        for &rule_index in ruleset.rules.candidates(marker) {
            let entry = &ruleset.rules.entries[rule_index];
            let saved_pos_max = self.pos_max;
            if entry.literal
                && let Some(limit) = literal_max
                && limit < self.pos_max
            {
                self.pos_max = limit;
            }
            let matched = self.run_check(rule_index, entry);
            self.pos_max = saved_pos_max;

            if let Some(mut len) = matched {
                // Only literal text may be shortened; opaque constructs need
                // the full window.
                if let Some((start, end)) = self.pending_text
                    && entry.literal
                    && end == self.pos + len
                {
                    let bounded = literal_length(&self.src[self.pos..end]);
                    assert!(bounded > 0 && bounded <= len);
                    assert!(self.src.is_char_boundary(self.pos + bounded));
                    len = bounded;
                    self.pending_text = Some((start, self.pos + len));
                } else {
                    self.pending_text = None;
                }
                self.pos += len;
                return Some(len);
            }
        }

        let len = marker.len_utf8();
        self.advance_probe(len, true);
        Some(len)
    }

    /// Advance over a matched opaque inline construct at the cursor, if any.
    ///
    /// Same dispatch as [`probe_token`](Self::probe_token), but literal-text
    /// matches are declined so a boundary scanner can tell a construct apart
    /// from ordinary text without moving the cursor on failure.
    pub(in crate::parser::inline) fn probe_opaque_token(&mut self) -> Option<usize> {
        if self.pos == self.pos_max {
            return None;
        }

        let marker = self.remaining().chars().next().unwrap();
        let ruleset = self.ruleset;
        for &rule_index in ruleset.rules.candidates(marker) {
            let entry = &ruleset.rules.entries[rule_index];
            if entry.literal {
                continue;
            }

            if let Some(len) = self.run_check(rule_index, entry) {
                self.pending_text = None;
                self.pos += len;
                return Some(len);
            }
        }

        None
    }

    /// Advance syntax owned by a boundary scanner, retaining literal runs but
    /// ending them at opaque constructs. Session scratch remains available to
    /// subsequent checks (notably the code-span search cache).
    pub(in crate::parser::inline) fn advance_probe(&mut self, len: usize, literal: bool) {
        if literal {
            self.push_text(self.pos, self.pos + len);
        } else {
            self.pending_text = None;
        }
        self.pos += len;
    }

    /// Advance over one checked span without emitting nodes, for boundary scans.
    pub(crate) fn skip_token(&mut self) -> Option<usize> {
        stack::maybe_grow!(self.skip_token_inner())
    }

    #[inline(always)]
    fn skip_token_inner(&mut self) -> Option<usize> {
        if self.pos == self.pos_max {
            return None;
        }

        let span = (self.pos, self.pos_max);
        let truncated = if self.depth > self.md.max_nesting {
            // At the nesting limit every scan is treated as truncated; record it
            // so later scans over the same window see the same cutoff.
            self.scan_limit_cache().borrow_mut().truncated.insert(span);
            true
        } else {
            self.scan_limit_cache_if_init()
                .is_some_and(|cache| cache.borrow().truncated.contains(&span))
        };
        if truncated {
            let len = self.pos_max - self.pos;
            self.pending_text = Some((self.pos, self.pos_max));
            self.pos += len;
            return Some(len);
        }

        let marker = self.remaining().chars().next().unwrap();
        let ruleset = self.ruleset;
        for &rule_index in ruleset.rules.candidates(marker) {
            let entry = &ruleset.rules.entries[rule_index];
            if let Some(len) = self.run_check(rule_index, entry) {
                // Extend the pending text when the match is contiguous;
                // otherwise start an opaque token.
                if self
                    .pending_text
                    .is_none_or(|(_, end)| end != self.pos + len)
                {
                    self.pending_text = None;
                }
                self.pos += len;
                return Some(len);
            }
        }

        // Extend pending text in place without flushing nodes during skips.
        let len = marker.len_utf8();
        self.pending_text = Some((
            self.pending_text.map_or(self.pos, |(start, _)| start),
            self.pos + len,
        ));
        self.pos += len;

        Some(len)
    }

    #[inline(always)]
    fn run_check(&mut self, rule_index: usize, entry: &InlineRuleFns) -> Option<usize> {
        let check = |state: &mut InlineState<'_>| entry.check.call(state);
        #[cfg(debug_assertions)]
        let matched = crate::parser::inline::validation::check_inline(self, rule_index, check);
        #[cfg(not(debug_assertions))]
        let matched = check(self);

        if let Some(len) = matched {
            check_progress(rule_index, self.remaining(), len);
        }
        matched
    }
}

/// Assert that a successful check consumes a non-empty, in-bounds UTF-8 span.
#[inline]
fn check_progress(index: usize, remaining: &str, len: usize) {
    assert!(
        len > 0 && remaining.get(..len).is_some(),
        "inline rule {index} reported invalid check length {len}"
    );
}
