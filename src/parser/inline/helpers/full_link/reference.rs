use std::ops::Range;

#[derive(Debug, Clone)]
pub(super) enum LinkTarget {
    Inline {
        href: Option<String>,
        title: Option<String>,
    },
    /// Absolute byte range of the label used to look up the reference.
    Reference(Range<usize>),
}

pub(super) struct ParseLinkResult {
    pub(super) label_start: usize,
    pub(super) label_end: usize,
    pub(super) target: LinkTarget,
    pub(super) end: usize,
}
