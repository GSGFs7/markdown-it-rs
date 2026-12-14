//! Link recognition with shared boundary results.
//!
//! The recognizer works on a source window plus inherited nesting/link context; it
//! never emits nodes and never calls the link rules through the normal inline
//! dispatcher. `[` / `![` are handled by an explicit label loop, while every
//! other construct is advanced through its boundary check in a label-local
//! session, preserving literal runs and rule scratch. Nested candidates call this
//! same scanner, but bracket links are suppressed in the child state so the normal
//! dispatcher cannot re-enter this module.

use std::ops::Range;

use super::cache::{
    Candidate,
    CandidateKey,
    LabelEnd,
    LabelKey,
    LabelOutcome,
    Outcome,
    ProbeContext,
    plain_source_supported,
};
use super::config::InlineTargetFallback;
use super::reference::{LinkTarget, ParseLinkResult};
use super::target::{LinkTargetScan, scan_link_target};
use crate::parser::inline::{InlineParser, InlineState};
use crate::reference::ReferenceMap;

const STACK_RED_ZONE: usize = 64 * 1024;
const STACK_GROW_SIZE: usize = 1024 * 1024;

/// What scan results to retain in `LinkScanCache` for later probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanRetention {
    /// Outer `run` calls: keep neither the candidate nor its outer label.
    None,
    /// Outer `check` calls: retain the outer label boundary for subsequent runs.
    Label,
    /// Nested probes inside another label: retain both candidate and label.
    Full,
}

impl ScanRetention {
    fn retain_candidate(self) -> bool {
        matches!(self, Self::Full)
    }

    fn retain_label(self) -> bool {
        matches!(self, Self::Label | Self::Full)
    }
}

/// Active link rule capabilities compiled into [`RuleSet`](crate::parser::inline::RuleSet).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::parser::inline) struct LinkRuleFlags {
    pub(super) has_bracket_markers: bool,
    pub(super) has_bare_link: bool,
    pub(super) has_bang_link: bool,
}

impl LinkRuleFlags {
    pub(in crate::parser::inline) fn compile(
        parser: &InlineParser,
        has_bracket_markers: bool,
    ) -> Self {
        Self {
            has_bracket_markers,
            has_bare_link: parser.has_rule::<super::LinkScanner<false>>()
                || parser.has_rule::<super::LinkScanner<true>>(),
            has_bang_link: parser.has_rule::<super::LinkPrefixScanner<'!', true>>()
                || parser.has_rule::<super::LinkPrefixScanner<'!', false>>(),
        }
    }
}

/// Parameters for probing one `[` candidate at an absolute byte offset.
#[derive(Debug, Clone, Copy)]
struct CandidateQuery {
    start: usize,
    depth: u32,
    ctx: ProbeContext,
    enable_nested: bool,
    fallback: InlineTargetFallback,
    retention: ScanRetention,
}

/// Parameters for scanning one label body starting immediately after `[`.
#[derive(Debug, Clone, Copy)]
struct LabelQuery {
    start: usize,
    end_max: usize,
    depth: u32,
    ctx: ProbeContext,
    enable_nested: bool,
}

/// Fast-path result from the raw bracket index for a label's closing `]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlainClose {
    /// Exact closing `]` offset (empty label, or within budget with no cutoff or inner target).
    Closed(usize),
    /// Cannot close in this window/budget (past `pos_max` or hit a cutoff); skip `scan_label`.
    Rejected,
    /// Index cannot decide (ineligible, over budget, or inner target/reference); fall back to `scan_label`.
    NeedScan,
}

/// Immutable environment shared across a recursive link/label scan.
struct ScanEnv<'a> {
    references: Option<&'a ReferenceMap>,
}

impl<'a> ScanEnv<'a> {
    fn new(references: Option<&'a ReferenceMap>) -> Self {
        Self { references }
    }

    /// Reject candidates using indexes before allocating recognition results.
    /// A hook can still require a scan to preserve source-wide side effects.
    fn preflight(&self, state: &mut InlineState<'_>, start: usize) -> Option<bool> {
        let end_max = state.pos_max;
        if start >= end_max || state.src.as_bytes().get(start) != Some(&b'[') {
            return None;
        }

        // Cheap rejection for the common pathological case: no raw `]` in the
        // remaining window means no label can close at any nesting level.
        let label_start = start + 1;
        let may_have_reference = self
            .references
            .is_some_and(|references| !references.is_empty());

        // Short sources and the first opener in a long source scan directly with
        // `memchr` instead of allocating `ScanLimitCache` and position indexes.
        let direct = state.try_direct_link_preflight();
        let has_target = may_have_reference
            || if direct {
                memchr::memchr(b'(', &state.src.as_bytes()[label_start..end_max]).is_some()
            } else {
                let source = state.src.as_ref();
                state
                    .scan_limit_cache()
                    .borrow_mut()
                    .has_link_target(source, label_start, end_max)
            };
        // Without side-effect hooks there is no reason even to search/index
        // closers when no inline or reference target is possible.
        if !has_target && state.scan_hooks().is_empty() {
            return None;
        }
        let has_close = if direct {
            memchr::memchr(b']', &state.src.as_bytes()[label_start..end_max]).is_some()
        } else {
            let source = state.src.as_ref();
            state
                .scan_limit_cache()
                .borrow_mut()
                .has_link_close(source, label_start, end_max)
        };
        let forced_scan = !has_close
            && crate::parser::inline::scan_hooks_require_scan(state, label_start, end_max);
        if !has_close && !forced_scan {
            return None;
        }
        if forced_scan
            && state
                .scan_limit_cache()
                .borrow_mut()
                .link_scan
                .forced_suffix_scanned(label_start)
        {
            // The whole suffix has already been probed for source-wide effects.
            return None;
        }

        if !forced_scan && !has_target {
            return None;
        }

        Some(may_have_reference)
    }

    /// Scan one link/image candidate whose `[` is at `query.start` (absolute).
    fn scan_candidate_abs(&self, state: &mut InlineState<'_>, query: CandidateQuery) -> Outcome {
        // Impossible candidates need only the source indexes. Do not retain a
        // hash-map entry for every literal opener in a source without link syntax.
        let Some(may_have_reference) = self.preflight(state, query.start) else {
            return Outcome::fail(ProbeContext {
                link_level: query.ctx.link_level,
                special_scan_disabled: state.special_scan_disabled(),
            });
        };
        let key = CandidateKey {
            start: query.start,
            end: state.pos_max,
            enable_nested: query.enable_nested,
            fallback: query.fallback,
            ctx: query.ctx,
        };
        if let Some(outcome) = state
            .scan_limit_cache_if_init()
            .and_then(|cache| cache.borrow().link_scan.candidate(key, query.depth))
        {
            return outcome;
        }
        let outcome = self.scan_candidate_inner(state, query, may_have_reference);
        // Only nested probes populate this cache: overlapping label scans can
        // revisit them. Outer rules advance through the source and can reuse
        // nested/label boundaries without retaining another owned result per
        // opener. Nesting cutoffs and failed-label history are kept separately.
        if query.retention.retain_candidate() {
            state
                .scan_limit_cache()
                .borrow_mut()
                .link_scan
                .insert_candidate(key, query.depth, outcome.clone());
        }
        outcome
    }

    fn scan_candidate_inner(
        &self,
        state: &mut InlineState<'_>,
        query: CandidateQuery,
        may_have_reference: bool,
    ) -> Outcome {
        let end_max = state.pos_max;
        let label_start = query.start + 1;

        let (close, ctx) = match self.resolve_label_close(state, query, may_have_reference) {
            Ok(resolved) => resolved,
            Err(ctx) => return Outcome::fail(ctx),
        };

        let target = {
            let md = state.markdown_it();
            let source = state.src.as_ref();
            scan_link_target(md, source, close + 1, end_max, query.fallback)
        };

        match target {
            LinkTargetScan::Inline(target) => Outcome::matched(
                Candidate {
                    label_start,
                    label_end: close,
                    end: target.end,
                    target: LinkTarget::Inline {
                        href: target.href,
                        title: target.title,
                    },
                },
                ctx,
            ),
            LinkTargetScan::Reject => Outcome::fail(ctx),
            LinkTargetScan::Reference { resume } => {
                self.resolve_reference_target(state, label_start..close, resume, query.depth, ctx)
            }
        }
    }

    /// Determine the label's closing `]` offset and resulting [`ProbeContext`],
    /// returning `Err(ctx)` when the label cannot close.
    fn resolve_label_close(
        &self,
        state: &mut InlineState<'_>,
        query: CandidateQuery,
        may_have_reference: bool,
    ) -> Result<(usize, ProbeContext), ProbeContext> {
        match self.try_plain_close(state, query, may_have_reference) {
            PlainClose::Closed(close) => Ok((close, query.ctx)),
            PlainClose::Rejected => Err(query.ctx),
            PlainClose::NeedScan => {
                let label = self.scan_label(
                    state,
                    LabelQuery {
                        start: query.start + 1,
                        end_max: state.pos_max,
                        depth: query.depth.saturating_add(1),
                        ctx: query.ctx,
                        enable_nested: query.enable_nested,
                    },
                    query.retention.retain_label(),
                );
                match label.close() {
                    Some(close) => Ok((close, label.ctx)),
                    None => Err(label.ctx),
                }
            }
        }
    }

    /// Resolve the label closing offset via the raw bracket index when eligible.
    fn try_plain_close(
        &self,
        state: &mut InlineState<'_>,
        query: CandidateQuery,
        may_have_reference: bool,
    ) -> PlainClose {
        let end_max = state.pos_max;
        let label_start = query.start + 1;
        let budget = state.markdown_it().max_nesting.saturating_sub(query.depth) as usize;
        let plain = if state.scan_limit_cache_if_init().is_some()
            || (state.src.len() > 256 && plain_source_supported(state.src.as_ref(), state.ruleset))
        {
            let mut shared = state.scan_limit_cache().borrow_mut();
            let plain =
                shared
                    .link_scan
                    .plain_close(state.src.as_ref(), state.ruleset, query.start);
            if plain.is_some()
                && query.depth == 0
                && !query.enable_nested
                && !may_have_reference
                && query.ctx.link_level == 0
                && !query.ctx.special_scan_disabled
                && end_max == state.src.len()
                && shared.link_scan.reject_leading_openers(query.start, budget)
            {
                return PlainClose::Rejected;
            }
            plain
        } else {
            None
        };

        // Return `Closed` only when raw bracket pairing alone decides the label end.
        match plain {
            Some(Some((close, _))) if close >= end_max => PlainClose::Rejected,
            // An empty label cannot be cut off, so it never needs the cutoff check.
            Some(Some((close, _))) if close == label_start => PlainClose::Closed(close),
            Some(Some((close, max_depth))) if max_depth <= budget => {
                if state.scan_limit_cache_if_init().is_some_and(|cache| {
                    cache
                        .borrow()
                        .link_scan
                        .cutoff_before(label_start, end_max, close)
                }) {
                    return PlainClose::Rejected;
                }
                // A target inside the label may consume brackets differently than
                // plain pairing does, so only skip the scan when neither an inline
                // target nor a reference can appear inside it.
                let inner_has_target =
                    memchr::memchr(b'(', &state.src.as_bytes()[label_start..close]).is_some();
                if inner_has_target || may_have_reference {
                    PlainClose::NeedScan
                } else {
                    PlainClose::Closed(close)
                }
            }
            // Raw pairing cannot determine where a scan will spend its nesting budget.
            _ => PlainClose::NeedScan,
        }
    }

    /// Resolve a full, collapsed, or shortcut reference target after `label`.
    fn resolve_reference_target(
        &self,
        state: &mut InlineState<'_>,
        label: Range<usize>,
        resume: usize,
        depth: u32,
        ctx: ProbeContext,
    ) -> Outcome {
        let Some(references) = self.references else {
            return Outcome::fail(ctx);
        };
        let end_max = state.pos_max;

        let explicit = if state.src.as_bytes().get(resume) == Some(&b'[') && resume < end_max {
            let reference = self.scan_label(
                state,
                LabelQuery {
                    start: resume + 1,
                    end_max,
                    depth: depth.saturating_add(1),
                    ctx,
                    enable_nested: true,
                },
                true,
            );
            reference.close().map(|close| (close, reference))
        } else {
            None
        };

        let (ref_label, end, ctx) = match explicit {
            Some((reference_close, reference)) => {
                let ref_label = if reference_close == resume + 1 {
                    label.clone()
                } else {
                    resume + 1..reference_close
                };
                (ref_label, reference_close + 1, reference.ctx)
            }
            None => (label.clone(), label.end + 1, ctx),
        };

        if references.get(&state.src[ref_label.clone()]).is_none() {
            return Outcome::fail(ctx);
        }
        Outcome::matched(
            Candidate {
                label_start: label.start,
                label_end: label.end,
                end,
                target: LinkTarget::Reference(ref_label),
            },
            ctx,
        )
    }

    /// Scan a label body starting immediately after `[`.
    fn scan_label(
        &self,
        state: &mut InlineState<'_>,
        query: LabelQuery,
        retain_label: bool,
    ) -> LabelOutcome {
        let key = LabelKey {
            start: query.start,
            end: query.end_max,
            ctx: query.ctx,
            enable_nested: query.enable_nested,
        };
        if let Some(outcome) = state
            .scan_limit_cache_if_init()
            .and_then(|cache| cache.borrow().link_scan.label(key, query.depth))
        {
            return outcome;
        }

        let outcome = if !stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE) {
            self.scan_label_on_new_stack(state, query)
        } else {
            self.scan_label_inner(state, query)
        };
        if retain_label {
            state
                .scan_limit_cache()
                .borrow_mut()
                .link_scan
                .insert_label(key, query.depth, outcome);
        }
        outcome
    }

    #[cold]
    #[inline(never)]
    fn scan_label_on_new_stack(
        &self,
        state: &mut InlineState<'_>,
        query: LabelQuery,
    ) -> LabelOutcome {
        stacker::grow(STACK_GROW_SIZE, || self.scan_label_inner(state, query))
    }

    fn scan_label_inner(&self, state: &mut InlineState<'_>, query: LabelQuery) -> LabelOutcome {
        let mut ctx = query.ctx;

        if state.src.as_bytes().get(query.start) == Some(&b']') {
            return LabelOutcome::closed(query.start, ctx);
        }

        if query.depth > state.markdown_it().max_nesting {
            state
                .scan_limit_cache()
                .borrow_mut()
                .link_scan
                .insert_cutoff(query.start, query.end_max);
            return LabelOutcome::unclosed(ctx);
        }

        // One child per label, rather than one per token: checks share pending
        // literal text and scratch while the parent cursor stays untouched.
        let Some(mut session) = state.child_state_at(
            query.start - state.pos..query.end_max - state.pos,
            query.depth,
            ctx.link_level,
        ) else {
            return LabelOutcome::unclosed(ctx);
        };
        session.suppress_bracket_links = true;
        let state = &mut session;

        let rules = state.ruleset.link_rule_flags();
        let mut next_bracket = if rules.has_bracket_markers {
            None
        } else {
            memchr::memchr2(
                b'[',
                b']',
                &state.src.as_bytes()[query.start..query.end_max],
            )
            .map(|offset| query.start + offset)
        };
        let mut level = 1usize;

        while state.pos < query.end_max {
            let pos = state.pos;
            let ch = state.remaining().chars().next().unwrap();
            if ch == ']' {
                level -= 1;
                if level == 0 {
                    return LabelOutcome::closed(pos, ctx);
                }
                state.advance_probe(1, true);
                continue;
            }

            if state
                .scan_limit_cache_if_init()
                .is_some_and(|cache| cache.borrow().link_scan.cutoff(pos, query.end_max))
            {
                return LabelOutcome::unclosed(ctx);
            }

            if ch == '[' {
                if !rules.has_bare_link {
                    level += 1;
                    state.advance_probe(1, true);
                    continue;
                }
                if let Some(outcome) =
                    self.probe_nested_link(state, query, pos, &mut ctx, &mut level)
                {
                    return outcome;
                }
                continue;
            }

            if rules.has_bang_link && ch == '!' && state.remaining().starts_with("![") {
                if let Some(outcome) = self.probe_nested_image(state, query, pos, &mut ctx) {
                    return outcome;
                }
                continue;
            }

            if !advance_label_token(
                state,
                pos,
                query.end_max,
                rules.has_bracket_markers,
                &mut next_bracket,
            ) {
                return LabelOutcome::unclosed(ctx);
            }
            ctx = ProbeContext {
                link_level: state.link_level,
                special_scan_disabled: state.special_scan_disabled(),
            };
        }

        LabelOutcome::unclosed(ctx)
    }

    fn probe_nested_link(
        &self,
        state: &mut InlineState<'_>,
        query: LabelQuery,
        pos: usize,
        ctx: &mut ProbeContext,
        level: &mut usize,
    ) -> Option<LabelOutcome> {
        // Failed labels are indexed by the context entering the probe.
        // HTML inside it may change the returned link level or disable
        // special HTML; looking up that returned context misses the failure
        // and rescans the same unclosed suffix at every enclosing opener.
        let nested_allows_links = false;
        let nested_label = LabelKey::after(pos, query.end_max, *ctx, nested_allows_links);
        let nested = self.scan_candidate_abs(
            state,
            CandidateQuery {
                start: pos,
                depth: query.depth,
                ctx: *ctx,
                enable_nested: nested_allows_links,
                fallback: InlineTargetFallback::Reference,
                retention: ScanRetention::Full,
            },
        );
        *ctx = nested.ctx;
        state.link_level = ctx.link_level;

        if let Some(candidate) = nested.candidate {
            if !query.enable_nested {
                return Some(LabelOutcome::blocked(*ctx));
            }
            state.advance_probe(candidate.end - pos, false);
        } else {
            // A failed plain link label can terminate the outer scan too,
            // unless this outer label accepts the link that blocked it.
            let failed = state
                .scan_limit_cache_if_init()
                .and_then(|cache| cache.borrow().link_scan.failed_label(nested_label));
            if let Some(failed) = failed
                && (!query.enable_nested || !matches!(failed.end, LabelEnd::BlockedByLink))
            {
                return Some(failed);
            }
            *level += 1;
            state.advance_probe(1, true);
        }
        None
    }

    fn probe_nested_image(
        &self,
        state: &mut InlineState<'_>,
        query: LabelQuery,
        pos: usize,
        ctx: &mut ProbeContext,
    ) -> Option<LabelOutcome> {
        let image_label = LabelKey::after(pos + 1, query.end_max, *ctx, true);
        let nested = self.scan_candidate_abs(
            state,
            CandidateQuery {
                start: pos + 1,
                depth: query.depth,
                ctx: *ctx,
                enable_nested: true,
                fallback: InlineTargetFallback::Reject,
                retention: ScanRetention::Full,
            },
        );
        *ctx = nested.ctx;
        state.link_level = ctx.link_level;

        if let Some(candidate) = nested.candidate {
            state.advance_probe(candidate.end - pos, false);
        } else if state
            .scan_limit_cache_if_init()
            .and_then(|cache| cache.borrow().link_scan.failed_label(image_label))
            .is_some()
        {
            // A label that fails even with nested links allowed also
            // blocks the outer label when its opener is treated as raw.
            return Some(LabelOutcome::unclosed(*ctx));
        } else {
            state.advance_probe(1, true);
        }
        None
    }
}

fn advance_label_token(
    state: &mut InlineState<'_>,
    pos: usize,
    end_max: usize,
    has_bracket_markers: bool,
    next_bracket: &mut Option<usize>,
) -> bool {
    let probed = if has_bracket_markers {
        state.probe_token()
    } else {
        if next_bracket.is_some_and(|next| next <= pos) {
            *next_bracket = memchr::memchr2(b'[', b']', &state.src.as_bytes()[pos..end_max])
                .map(|offset| pos + offset);
        }
        match *next_bracket {
            Some(limit) => state.probe_token_with_literal_limit(limit - pos),
            None => state.probe_token(),
        }
    };
    probed.is_some()
}

/// Module-internal bridge used by `candidate.rs`. Positions in the returned
/// result are relative to `state.remaining()`.
pub(super) fn scan_candidate(
    state: &mut InlineState<'_>,
    pos: usize,
    enable_nested: bool,
    fallback: InlineTargetFallback,
    references: Option<&ReferenceMap>,
    retention: ScanRetention,
) -> Option<ParseLinkResult> {
    let base = state.pos;
    let env = ScanEnv::new(references);
    let outcome = env.scan_candidate_abs(
        state,
        CandidateQuery {
            start: base + pos,
            depth: state.depth,
            ctx: ProbeContext {
                link_level: state.link_level,
                special_scan_disabled: state.special_scan_disabled(),
            },
            enable_nested,
            fallback,
            retention,
        },
    );
    outcome.candidate.map(|candidate| ParseLinkResult {
        label_start: candidate.label_start - base,
        label_end: candidate.label_end - base,
        target: candidate.target,
        end: candidate.end - base,
    })
}

#[cfg(test)]
#[path = "tests/scan.rs"]
mod tests;
