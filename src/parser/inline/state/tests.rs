use super::*;
use crate::parser::inline::dispatch::{InlineCheckFn, InlineRunFn};
use crate::parser::inline::{InlineCheckRunner, InlineRuleFns, InlineRunRunner};

mod builtin_and_pair;
mod dispatch;
mod nested_check;
#[cfg(feature = "linkify")]
pub(super) mod scan_cache_counter;
mod session;

impl RuleSet {
    fn new(entries: Vec<InlineRuleFns>) -> Self {
        #[cfg(debug_assertions)]
        let entries = entries
            .into_iter()
            .enumerate()
            .map(|(index, entry)| (index.to_string().into(), entry))
            .collect();
        Self::compile(entries, |_| {
            crate::parser::inline::helpers::full_link::LinkRuleFlags::default()
        })
    }

    #[cfg(debug_assertions)]
    fn new_named(name: &'static str, entry: InlineRuleFns) -> Self {
        Self::compile(vec![(name.into(), entry)], |_| {
            crate::parser::inline::helpers::full_link::LinkRuleFlags::default()
        })
    }
}

impl<'a> InlineState<'a> {
    #[cfg(feature = "linkify")]
    pub(crate) fn take_scan_cache_creations() -> usize {
        scan_cache_counter::take()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        document: &'a mut Document,
        source: &'a str,
        start: usize,
        end: usize,
        md: &'a MarkdownIt,
        ruleset: &'a RuleSet,
        depth: u32,
        link_level: i32,
    ) -> Self {
        #[cfg(debug_assertions)]
        crate::parser::inline::debug::inline_range(source, start, end);
        Self {
            src: Cow::Borrowed(source),
            pos_min: start,
            pos: start,
            pos_max: end,
            md,
            #[cfg(feature = "sourcemap")]
            mapping: Cow::Borrowed(&[(0, 0)]),
            depth,
            inline_ext: InlineRootExtSet::new(),
            scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
            scan_hooks: Cow::Owned(OnceCell::new()),
            root_ext: None,
            links: LinkContext {
                link_level,
                ..LinkContext::default()
            },
            suppression: ProbeSuppression::default(),
            ruleset,
            nodes: NodeChildren::new(),
            delimiters: crate::parser::inline::helpers::emph_pair::PendingDelimiters::new(),
            document,
            pending_text: None,
        }
    }
}

// Test shorthand for a nested boundary scan; production uses child_state directly.
fn scan<'s>(state: &'s mut InlineState<'_>, range: Range<usize>) -> Option<InlineState<'s>> {
    state.child_state(range)
}

fn check_rule(check: InlineCheckFn) -> InlineRuleFns {
    InlineRuleFns {
        run: InlineRunRunner::Static(panic_run),
        check: InlineCheckRunner::Static(check),
        marker: '\0',
        literal: false,
    }
}

fn run_rule_with_marker(run: InlineRunFn, marker: char) -> InlineRuleFns {
    InlineRuleFns {
        run: InlineRunRunner::Static(run),
        check: InlineCheckRunner::Static(panic_check),
        marker,
        literal: false,
    }
}

fn run_rule(run: InlineRunFn) -> InlineRuleFns {
    run_rule_with_marker(run, '\0')
}

fn panic_check(_: &mut InlineState<'_>) -> Option<usize> {
    unreachable!("rule check must not be called")
}

fn panic_run(_: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
    unreachable!("rule run must not be called")
}

#[derive(Debug, Default)]
struct SessionScratch(usize);

fn parent_state<'a>(
    document: &'a mut Document,
    md: &'a MarkdownIt,
    ruleset: &'a RuleSet,
) -> InlineState<'a> {
    let mut inline_ext = InlineRootExtSet::new();
    inline_ext.insert(SessionScratch(41));
    InlineState {
        src: Cow::Owned("前{ 雪\n次 }尾".to_owned()),
        pos_min: 0,
        pos: 3,
        pos_max: 14,
        md,
        #[cfg(feature = "sourcemap")]
        mapping: Cow::Owned(vec![(0, 10), (9, 30)]),
        depth: 0,
        inline_ext,
        scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
        scan_hooks: Cow::Owned(OnceCell::new()),
        root_ext: None,
        links: LinkContext {
            link_level: 2,
            ..LinkContext::default()
        },
        suppression: ProbeSuppression::default(),
        ruleset,
        nodes: vec![document.create_node(Text::new("sentinel"))].into(),
        delimiters: crate::parser::inline::helpers::emph_pair::PendingDelimiters::new(),
        document,
        pending_text: Some((0, 3)),
    }
}

/// Inline state with a small source and no pending text, for check tests.
fn check_state<'a>(
    document: &'a mut Document,
    md: &'a MarkdownIt,
    ruleset: &'a RuleSet,
    source: &str,
) -> InlineState<'a> {
    InlineState {
        src: Cow::Owned(source.to_owned()),
        pos_min: 0,
        pos: 0,
        pos_max: source.len(),
        md,
        #[cfg(feature = "sourcemap")]
        mapping: Cow::Owned(vec![(0, 0)]),
        depth: 0,
        inline_ext: InlineRootExtSet::new(),
        scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
        scan_hooks: Cow::Owned(OnceCell::new()),
        root_ext: None,
        links: LinkContext::default(),
        suppression: ProbeSuppression::default(),
        ruleset,
        nodes: NodeChildren::new(),
        delimiters: crate::parser::inline::helpers::emph_pair::PendingDelimiters::new(),
        document,
        pending_text: None,
    }
}

fn check_state_with_level<'a>(
    document: &'a mut Document,
    md: &'a MarkdownIt,
    ruleset: &'a RuleSet,
    source: &str,
    link_level: i32,
) -> InlineState<'a> {
    let mut state = check_state(document, md, ruleset, source);
    state.links.link_level = link_level;
    state
}

#[derive(Debug, PartialEq, Eq)]
struct CheckParentSnapshot {
    cursor: (usize, usize, u32, i32),
    pending_text: Option<(usize, usize)>,
    source: String,
    #[cfg(feature = "sourcemap")]
    mapping: crate::parser::inline::InlineMapping,
    inline_ext: String,
    root_ext: String,
    nodes: String,
}

fn check_parent_snapshot(state: &InlineState<'_>) -> CheckParentSnapshot {
    CheckParentSnapshot {
        cursor: (
            state.pos,
            state.pos_max,
            state.depth,
            state.links.link_level,
        ),
        pending_text: state.pending_text,
        source: state.src.to_string(),
        #[cfg(feature = "sourcemap")]
        mapping: state.mapping.to_vec(),
        inline_ext: format!("{:?}", state.inline_ext),
        root_ext: format!("{:?}", state.root_ext),
        nodes: state
            .nodes
            .iter()
            .map(|&id| format!("{:?}", state.document.subtree(id).collect::<Vec<_>>()))
            .collect(),
    }
}

fn test_mapping(entries: &[(usize, usize)]) -> crate::parser::inline::InlineMapping {
    #[cfg(feature = "sourcemap")]
    {
        entries.to_vec()
    }
    #[cfg(not(feature = "sourcemap"))]
    {
        let _ = entries;
        crate::parser::inline::InlineMapping
    }
}
