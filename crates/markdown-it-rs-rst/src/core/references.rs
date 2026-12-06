//! Resolve named (`Python_`, `` `phrase`_ ``), anonymous (`foo__`, `` `bar`__ ``),
//! footnote/citation (`[1]_`, `[#]_`, `[*]_`, `[CIT]_`) references, and standalone
//! bare URLs (`https://...`, `mailto:...`) in source order.

use markdown_it::MarkdownIt;
use markdown_it::document::{NodeId, StructuralEvent, Text};
use markdown_it::parser::core::{CoreRule, CoreState};

use super::directives::DirectivePostProcessor;
use crate::block::explicit::FootnoteDef;
use crate::block::literal_or_quote::LiteralBlock;
use crate::inline::literal::InlineLiteral;
use crate::inline::role_or_ref::{
    FootnoteRef,
    PendingFootnoteRef,
    PendingReference,
    RstLink,
    RstRole,
};
use crate::inline::{is_valid_end_after, is_valid_start_before};
use crate::options::{FootnoteMap, RstDiagnostics, TargetMap};

/// Core rule resolving `.rst` hyperlink, footnote, citation, and bare URL references.
#[derive(Default)]
pub struct ReferenceResolver;

#[derive(Debug)]
enum InlineSpanKind {
    Ref { name_end: usize, anonymous: bool },
    Url { href_start: usize },
    Email,
}

#[derive(Debug)]
struct InlineSpan {
    start: usize,
    end: usize,
    kind: InlineSpanKind,
}

fn is_ref_word_char(ch: char) -> bool {
    ch.is_alphanumeric()
}

fn is_ref_internal_punct(ch: char) -> bool {
    matches!(ch, '-' | '_' | '.' | '+')
}

/// Try to match a standalone URL (`http://`, `https://`, `ftp://`, `mailto:`) at `pos`.
fn scan_bare_url(text: &str, pos: usize) -> Option<(usize, usize)> {
    let rem = &text[pos..];
    let scheme_len = if rem.starts_with("https://") {
        8
    } else if rem.starts_with("http://") {
        7
    } else if rem.starts_with("ftp://") {
        6
    } else if rem.starts_with("mailto:") {
        7
    } else {
        return None;
    };

    let after_scheme = &rem[scheme_len..];
    let raw_len = after_scheme
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`'))
        .unwrap_or(after_scheme.len());
    if raw_len == 0 {
        return None;
    }

    let mut end = pos + scheme_len + raw_len;
    // Trim trailing sentence punctuation and unmatched closing brackets/parens.
    while end > pos + scheme_len {
        let last = text[..end].chars().next_back().unwrap();
        let trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => {
                let slice = &text[pos..end];
                slice.matches(')').count() > slice.matches('(').count()
            }
            ']' => {
                let slice = &text[pos..end];
                slice.matches(']').count() > slice.matches('[').count()
            }
            '}' => {
                let slice = &text[pos..end];
                slice.matches('}').count() > slice.matches('{').count()
            }
            _ => false,
        };
        if trim {
            end -= last.len_utf8();
        } else {
            break;
        }
    }

    if end <= pos + scheme_len {
        return None;
    }
    Some((pos, end))
}

fn is_email_local_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

/// Try to match a standalone email address (`user@example.com`) at `pos`.
fn scan_bare_email(text: &str, pos: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    if pos >= bytes.len() || !bytes[pos].is_ascii_alphanumeric() {
        return None;
    }

    let mut cursor = pos;
    while cursor < bytes.len() && is_email_local_byte(bytes[cursor]) {
        cursor += 1;
    }
    if cursor == pos || cursor >= bytes.len() || bytes[cursor] != b'@' {
        return None;
    }
    let local = &text[pos..cursor];
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return None;
    }

    let domain_start = cursor + 1;
    let mut domain_end = domain_start;
    while domain_end < bytes.len() && is_email_domain_byte(bytes[domain_end]) {
        domain_end += 1;
    }
    // Trim trailing dots/hyphens that belong to surrounding sentence punctuation.
    while domain_end > domain_start && matches!(bytes[domain_end - 1], b'.' | b'-') {
        domain_end -= 1;
    }

    let domain = &text[domain_start..domain_end];
    if !domain.contains('.') {
        return None;
    }
    let mut label_count = 0usize;
    let mut last_label = "";
    for label in domain.split('.') {
        if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
            return None;
        }
        label_count += 1;
        last_label = label;
    }
    if label_count < 2
        || last_label.len() < 2
        || !last_label.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    if !is_valid_end_after(text[domain_end..].chars().next()) {
        return None;
    }

    Some((pos, domain_end))
}

/// Find bare-word references (`Python_`, `foo__`), standalone URLs, and emails inside plain `Text`.
fn find_inline_spans(text: &str) -> Vec<InlineSpan> {
    let has_under = text.contains('_');
    let has_colon = text.contains(':');
    let has_at = text.contains('@');
    if !has_under && !has_colon && !has_at {
        return Vec::new();
    }

    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        let prev = text[..i].chars().next_back();

        // 1. Standalone URL (`https://...`, `http://...`, `ftp://...`, `mailto:...`)
        if has_colon
            && matches!(ch, 'h' | 'f' | 'm')
            && is_valid_start_before(prev)
            && let Some((start, end)) = scan_bare_url(text, i)
        {
            spans.push(InlineSpan {
                start,
                end,
                kind: InlineSpanKind::Url { href_start: start },
            });
            i = end;
            continue;
        }

        // 1b. Standalone email address (`user@example.com`)
        if has_at
            && ch.is_ascii_alphanumeric()
            && is_valid_start_before(prev)
            && let Some((start, end)) = scan_bare_email(text, i)
        {
            spans.push(InlineSpan {
                start,
                end,
                kind: InlineSpanKind::Email,
            });
            i = end;
            continue;
        }

        // 2. Bare-word postfix reference (`Python_`, `foo__`)
        if !has_under || !is_ref_word_char(ch) {
            i += ch.len_utf8();
            continue;
        }
        if !is_valid_start_before(prev) {
            while i < bytes.len() {
                let c = text[i..].chars().next().unwrap();
                if !(is_ref_word_char(c) || is_ref_internal_punct(c)) {
                    break;
                }
                i += c.len_utf8();
            }
            continue;
        }

        let start = i;
        let mut cursor = i + ch.len_utf8();
        let mut last_word_end = cursor;
        while cursor < bytes.len() {
            let c = text[cursor..].chars().next().unwrap();
            if is_ref_word_char(c) {
                cursor += c.len_utf8();
                last_word_end = cursor;
            } else if is_ref_internal_punct(c) {
                let next_pos = cursor + c.len_utf8();
                if let Some(next_ch) = text[next_pos..].chars().next()
                    && is_ref_word_char(next_ch)
                {
                    cursor = next_pos + next_ch.len_utf8();
                    last_word_end = cursor;
                    continue;
                }
                break;
            } else {
                break;
            }
        }

        let tail = &text[last_word_end..];
        let matched = if let Some(after) = tail.strip_prefix("__") {
            is_valid_end_after(after.chars().next()).then_some((last_word_end + 2, true))
        } else if let Some(after) = tail.strip_prefix('_') {
            is_valid_end_after(after.chars().next()).then_some((last_word_end + 1, false))
        } else {
            None
        };

        if let Some((end, anonymous)) = matched {
            spans.push(InlineSpan {
                start,
                end,
                kind: InlineSpanKind::Ref {
                    name_end: last_word_end,
                    anonymous,
                },
            });
            i = end;
        } else {
            i = cursor.max(i + ch.len_utf8());
        }
    }

    spans
}

enum RefSite {
    Pending(NodeId),
    PendingFootnote(NodeId),
    PlainText(NodeId),
}

impl CoreRule for ReferenceResolver {
    const NAMES: &'static [&'static str] = &["rst_references"];

    fn run(&self, state: &mut CoreState<'_>) {
        // Assign footnote & citation numbers in two passes (manual numbers first)
        // before resolving any inline references.
        let mut footnote_defs: Vec<(NodeId, String)> = Vec::new();
        state.document.walk(state.document.root(), |id| {
            if let Some(def) = state.document.value::<FootnoteDef>(id) {
                footnote_defs.push((id, def.raw_label.clone()));
            }
        });
        if !footnote_defs.is_empty() {
            state.with_root_ext(|document, root_ext| {
                let assigned = root_ext
                    .get_or_insert_default::<FootnoteMap>()
                    .finalize_definitions(&footnote_defs);
                let targets = root_ext.get_or_insert_default::<TargetMap>();
                for (id, entry) in assigned {
                    if let Some(def) = document.value_mut::<FootnoteDef>(id) {
                        let raw = def.raw_label.trim();
                        if let Some(auto_name) = raw.strip_prefix('#')
                            && !auto_name.is_empty()
                        {
                            targets.define_implicit(auto_name, format!("#{}", entry.id));
                        } else if entry.is_citation && !raw.is_empty() {
                            targets.define_implicit(raw, format!("#{}", entry.id));
                        }
                        def.id = entry.id;
                        def.label = entry.label;
                        def.is_citation = entry.is_citation;
                    }
                }
            });
        }

        let mut sites: Vec<RefSite> = Vec::new();
        let mut skip_depth = 0usize;

        for event in state.document.events(state.document.root()) {
            match event {
                StructuralEvent::Enter(node) => {
                    if skip_depth > 0
                        || node.is::<RstLink>()
                        || node.is::<RstRole>()
                        || node.is::<InlineLiteral>()
                        || node.is::<LiteralBlock>()
                    {
                        skip_depth += 1;
                    }
                }
                StructuralEvent::Exit(_) => {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                StructuralEvent::Leaf(node) => {
                    if skip_depth > 0 {
                        continue;
                    }
                    if node.is::<PendingReference>() {
                        sites.push(RefSite::Pending(node.id()));
                    } else if node.is::<PendingFootnoteRef>() {
                        sites.push(RefSite::PendingFootnote(node.id()));
                    } else if let Some(text) = node.cast::<Text>()
                        && (text.as_str().contains('_')
                            || text.as_str().contains(':')
                            || text.as_str().contains('@'))
                    {
                        sites.push(RefSite::PlainText(node.id()));
                    }
                }
            }
        }

        if sites.is_empty() {
            return;
        }

        let md = state.markdown_it();
        state.with_root_ext(|document, root_ext| {
            let mut unresolved = Vec::new();

            for site in sites {
                match site {
                    RefSite::Pending(id) => {
                        let Some(pref) = document.value::<PendingReference>(id).cloned() else {
                            continue;
                        };
                        let resolved = if pref.anonymous {
                            root_ext
                                .get_mut::<TargetMap>()
                                .and_then(TargetMap::next_anonymous)
                                .map(str::to_owned)
                        } else {
                            root_ext
                                .get::<TargetMap>()
                                .and_then(|targets| targets.resolve(&pref.label))
                                .map(str::to_owned)
                        };

                        let replacement = if let Some(href) = resolved {
                            let href = md.link_formatter.normalize_link(&href);
                            document.create_node(RstLink {
                                href,
                                text: Some(pref.text),
                            })
                        } else {
                            unresolved.push(if pref.anonymous {
                                "Anonymous hyperlink mismatch".to_owned()
                            } else {
                                format!("Unknown target name: \"{}\"", pref.label)
                            });
                            document.create_node(Text::new(pref.text))
                        };
                        document.replace_node(id, replacement);
                    }
                    RefSite::PendingFootnote(id) => {
                        let Some(pref) = document.value::<PendingFootnoteRef>(id).cloned() else {
                            continue;
                        };
                        let resolved = root_ext
                            .get_mut::<FootnoteMap>()
                            .and_then(|map| map.resolve(&pref.raw_label));

                        let replacement = if let Some(entry) = resolved {
                            document.create_node(FootnoteRef {
                                href: format!("#{}", entry.id),
                                label: entry.label,
                                is_citation: entry.is_citation,
                            })
                        } else {
                            unresolved.push(format!(
                                "Unknown footnote/citation target: \"{}\"",
                                pref.raw_label
                            ));
                            document.create_node(Text::new(format!("[{}]_", pref.raw_label)))
                        };
                        document.replace_node(id, replacement);
                    }
                    RefSite::PlainText(id) => {
                        let Some(content) = document.text(id).map(str::to_owned) else {
                            continue;
                        };
                        let spans = find_inline_spans(&content);
                        if spans.is_empty() {
                            continue;
                        }

                        let mut pieces: Vec<NodeId> = Vec::with_capacity(spans.len() * 2 + 1);
                        let mut prev_end = 0;
                        for span in spans {
                            if span.start > prev_end {
                                pieces.push(
                                    document.create_node(Text::new(&content[prev_end..span.start])),
                                );
                            }
                            match span.kind {
                                InlineSpanKind::Url { href_start } => {
                                    let raw = &content[href_start..span.end];
                                    let display = raw.strip_prefix("mailto:").unwrap_or(raw);
                                    let href = md.link_formatter.normalize_link(raw);
                                    pieces.push(document.create_node(RstLink {
                                        href,
                                        text: Some(display.to_owned()),
                                    }));
                                }
                                InlineSpanKind::Email => {
                                    let email = &content[span.start..span.end];
                                    let href = md
                                        .link_formatter
                                        .normalize_link(&format!("mailto:{email}"));
                                    pieces.push(document.create_node(RstLink {
                                        href,
                                        text: Some(email.to_owned()),
                                    }));
                                }
                                InlineSpanKind::Ref {
                                    name_end,
                                    anonymous,
                                } => {
                                    let name = &content[span.start..name_end];
                                    let resolved = if anonymous {
                                        root_ext
                                            .get_mut::<TargetMap>()
                                            .and_then(TargetMap::next_anonymous)
                                            .map(str::to_owned)
                                    } else {
                                        root_ext
                                            .get::<TargetMap>()
                                            .and_then(|targets| targets.resolve(name))
                                            .map(str::to_owned)
                                    };
                                    if let Some(href) = resolved {
                                        let href = md.link_formatter.normalize_link(&href);
                                        pieces.push(document.create_node(RstLink {
                                            href,
                                            text: Some(name.to_owned()),
                                        }));
                                    } else {
                                        unresolved.push(if anonymous {
                                            "Anonymous hyperlink mismatch".to_owned()
                                        } else {
                                            format!("Unknown target name: \"{name}\"")
                                        });
                                        pieces.push(document.create_node(Text::new(
                                            &content[span.start..span.end],
                                        )));
                                    }
                                }
                            }
                            prev_end = span.end;
                        }
                        if prev_end < content.len() {
                            pieces.push(document.create_node(Text::new(&content[prev_end..])));
                        }

                        let mut iter = pieces.into_iter();
                        if let Some(first) = iter.next() {
                            document.replace_node(id, first);
                            let mut anchor = first;
                            for extra in iter {
                                document.insert_after(anchor, extra);
                                anchor = extra;
                            }
                        }
                    }
                }
            }

            if !unresolved.is_empty() {
                let diags = root_ext.get_or_insert_default::<RstDiagnostics>();
                for msg in unresolved {
                    diags.push(msg);
                }
            }
        });
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<ReferenceResolver>()
        .after::<DirectivePostProcessor>();
}
