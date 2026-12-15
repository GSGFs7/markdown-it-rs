//! HTML output helpers shared by the built-in HTML renderers.

use std::borrow::Cow;
use std::collections::HashMap;
use std::marker::PhantomData;

use super::{NodeRenderer, RenderContext, Writer};
use crate::document::{HtmlAttribute, Node, NodeValue};

/// Link-like payloads that render as `<a href="…">`.
///
/// Links from the CommonMark link rule, autolinks and linkify only differ in
/// where the destination comes from; the HTML output is identical.
pub(crate) trait LinkValue: NodeValue {
    fn href(&self) -> &str;

    /// Optional `title` attribute. Empty titles are omitted.
    fn title(&self) -> Option<&str> {
        None
    }
}

/// HTML renderer for any [`LinkValue`].
pub(crate) struct LinkHtmlRenderer<T>(PhantomData<fn() -> T>);

impl<T: LinkValue> LinkHtmlRenderer<T> {
    pub(crate) fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: LinkValue> NodeRenderer<T> for LinkHtmlRenderer<T> {
    fn render(&self, node: &Node, value: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        render_html_link(node, value.href(), value.title(), context, output);
    }
}

fn render_html_link(
    node: &Node,
    url: &str,
    title: Option<&str>,
    context: &mut RenderContext<'_>,
    output: &mut Writer,
) {
    let title = title.filter(|title| !title.is_empty());
    if node.attrs().is_empty() && title.is_none() {
        // A lone href needs no attribute grouping.
        output.write_str("<a href=\"");
        output.write_escaped_html(url);
        output.write_str("\">");
    } else {
        let extra = [("href", url), ("title", title.unwrap_or_default())];
        write_html_open_with(
            output,
            "a",
            node.attrs(),
            extra[..1 + usize::from(title.is_some())].iter().copied(),
        );
    }
    context.render_children(node.id(), output);
    write_html_close(output, "a");
}

/// Write attributes, merging same-named `class`/`style` values and keeping every
/// other duplicate as its own attribute.
///
/// Values in `extra` are appended after `attrs` without cloning either list.
fn write_html_attrs<'a, I>(output: &mut Writer, attrs: &'a [HtmlAttribute], extra: I)
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
    I::IntoIter: Clone,
{
    /// Below this many attributes a linear scan beats building a map.
    const LINEAR_SCAN_LIMIT: usize = 8;

    let extra = extra.into_iter();
    let exact_extra = match extra.size_hint() {
        (lo, Some(hi)) if lo == hi => Some(lo),
        _ => None,
    };
    let attrs_len = attrs.len();
    let attrs = attrs
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .chain(extra);
    let count = match exact_extra {
        Some(extra_len) => attrs_len + extra_len,
        None => attrs.clone().take(LINEAR_SCAN_LIMIT + 1).count(),
    };
    if count == 0 {
        return;
    }

    if count <= LINEAR_SCAN_LIMIT {
        // O(n^2), but with no allocation and a tiny `n`.
        for (index, (name, _)) in attrs.clone().enumerate() {
            let seen_before = attrs
                .clone()
                .take(index)
                .any(|(previous, _)| previous == name);
            if seen_before {
                continue;
            }

            write_html_attr_group(
                output,
                name,
                attrs
                    .clone()
                    .filter_map(|(candidate, value)| (candidate == name).then_some(value)),
            );
        }
        return;
    }

    // Large lists: group by name in one pass, remembering first-seen order.
    let mut values = HashMap::<&str, Vec<&str>>::new();
    let mut order = Vec::with_capacity(if exact_extra.is_some() {
        count
    } else {
        attrs.size_hint().0
    });
    for (name, value) in attrs {
        values
            .entry(name)
            .or_insert_with(|| {
                order.push(name);
                Vec::new()
            })
            .push(value);
    }
    for name in order {
        if let Some(parts) = values.remove(name) {
            write_html_attr_group(output, name, parts.into_iter());
        }
    }
}

fn write_html_attr_group<'a>(
    output: &mut Writer,
    name: &str,
    values: impl Iterator<Item = &'a str>,
) {
    if name == "class" || name == "style" {
        output.write_char(' ');
        output.write_escaped_html(name);
        output.write_str("=\"");
        let separator = if name == "class" { ' ' } else { ';' };
        for (index, value) in values.enumerate() {
            if index != 0 {
                output.write_char(separator);
            }
            output.write_escaped_html(value);
        }
        output.write_char('"');
    } else {
        for value in values {
            output.write_char(' ');
            output.write_escaped_html(name);
            output.write_str("=\"");
            output.write_escaped_html(value);
            output.write_char('"');
        }
    }
}

#[inline]
pub(crate) fn write_html_open(output: &mut Writer, tag: &str, attrs: &[HtmlAttribute]) {
    if attrs.is_empty() {
        output.write_char('<');
        output.write_str(tag);
        output.write_char('>');
    } else {
        write_html_open_with_slow(output, tag, attrs, std::iter::empty());
    }
}

/// Write an opening HTML tag with `attrs` followed by `extra`.
///
/// Fast-paths the common case of a single extra attribute with empty `attrs`.
#[inline]
pub(crate) fn write_html_open_with<'a, I>(
    output: &mut Writer,
    tag: &str,
    attrs: &'a [HtmlAttribute],
    extra: I,
) where
    I: IntoIterator<Item = (&'a str, &'a str)>,
    I::IntoIter: Clone,
{
    let mut extra = extra.into_iter();
    if attrs.is_empty()
        && extra.size_hint() == (1, Some(1))
        && let Some((name, value)) = extra.next()
    {
        output.write_char('<');
        output.write_str(tag);
        output.write_char(' ');
        output.write_escaped_html(name);
        output.write_str("=\"");
        output.write_escaped_html(value);
        output.write_str("\">");
        return;
    }
    write_html_open_with_slow(output, tag, attrs, extra);
}

#[cold]
#[inline(never)]
fn write_html_open_with_slow<'a, I>(
    output: &mut Writer,
    tag: &str,
    attrs: &'a [HtmlAttribute],
    extra: I,
) where
    I: Iterator<Item = (&'a str, &'a str)> + Clone,
{
    output.write_char('<');
    output.write_str(tag);
    write_html_attrs(output, attrs, extra);
    output.write_char('>');
}

/// Stack buffer for formatting an unsigned integer without heap allocation.
pub(crate) struct U64Buf([u8; 20]);

impl U64Buf {
    #[inline]
    pub(crate) fn new() -> Self {
        Self([0u8; 20])
    }

    #[inline]
    pub(crate) fn format(&mut self, mut value: u64) -> &str {
        let mut pos = self.0.len();
        loop {
            pos -= 1;
            self.0[pos] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        std::str::from_utf8(&self.0[pos..]).expect("ASCII decimal digits are valid UTF-8")
    }
}

#[inline]
pub(crate) fn write_html_close(output: &mut Writer, tag: &str) {
    output.write_str("</");
    output.write_str(tag);
    output.write_char('>');
}

#[inline]
pub(crate) fn write_html_self_close(
    output: &mut Writer,
    tag: &str,
    attrs: &[HtmlAttribute],
    xhtml: bool,
) {
    if attrs.is_empty() {
        output.write_char('<');
        output.write_str(tag);
        if xhtml {
            output.write_str(" /");
        }
        output.write_char('>');
    } else {
        write_html_self_close_with_slow(output, tag, attrs, std::iter::empty(), xhtml);
    }
}

/// Write a self-closing HTML tag with `attrs` followed by `extra`.
#[inline]
pub(crate) fn write_html_self_close_with<'a, I>(
    output: &mut Writer,
    tag: &str,
    attrs: &'a [HtmlAttribute],
    extra: I,
    xhtml: bool,
) where
    I: IntoIterator<Item = (&'a str, &'a str)>,
    I::IntoIter: Clone,
{
    let extra = extra.into_iter();
    if attrs.is_empty() && extra.size_hint() == (0, Some(0)) {
        output.write_char('<');
        output.write_str(tag);
        if xhtml {
            output.write_str(" /");
        }
        output.write_char('>');
    } else {
        write_html_self_close_with_slow(output, tag, attrs, extra, xhtml);
    }
}

#[cold]
#[inline(never)]
fn write_html_self_close_with_slow<'a, I>(
    output: &mut Writer,
    tag: &str,
    attrs: &'a [HtmlAttribute],
    extra: I,
    xhtml: bool,
) where
    I: Iterator<Item = (&'a str, &'a str)> + Clone,
{
    output.write_char('<');
    output.write_str(tag);
    write_html_attrs(output, attrs, extra);
    if xhtml {
        output.write_str(" /");
    }
    output.write_char('>');
}

/// Escape `" < > &` with corresponding HTML entities.
/// ```
/// # use markdown_it::render::escape_html;
/// assert_eq!(escape_html("&\""), "&amp;&quot;");
/// ```
pub fn escape_html(str: &str) -> Cow<'_, str> {
    let Some(first) = find_first_html_escape(str.as_bytes()) else {
        return Cow::Borrowed(str);
    };

    // '"' -> "&quot;"
    let mut output = String::with_capacity(str.len() + 5);
    push_escaped_html_from(str, first, &mut output);
    Cow::Owned(output)
}

/// Append `str` into `output` with HTML special characters escaped, without
/// allocating an intermediate `String`.
#[inline]
pub(crate) fn write_escaped_html_to(str: &str, output: &mut String) {
    let Some(first) = find_first_html_escape(str.as_bytes()) else {
        output.push_str(str);
        return;
    };

    output.reserve(str.len() + 5);
    push_escaped_html_from(str, first, output);
}

#[inline]
fn find_first_html_escape(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 32 {
        bytes
            .iter()
            .position(|b| matches!(b, b'&' | b'<' | b'>' | b'"'))
    } else {
        let other = memchr::memchr3(b'&', b'<', b'>', bytes).unwrap_or(bytes.len());
        memchr::memchr(b'"', &bytes[..other]).or_else(|| (other < bytes.len()).then_some(other))
    }
}

fn push_escaped_html_from(str: &str, first: usize, output: &mut String) {
    output.push_str(&str[..first]);

    let mut start = first;
    for (offset, byte) in str[first..].bytes().enumerate() {
        let index = first + offset;
        macro_rules! append_escape {
            ($entity:literal) => {{
                if start != index {
                    output.push_str(&str[start..index]);
                }
                output.push_str($entity);
                start = index + 1;
            }};
        }
        match byte {
            b'&' => append_escape!("&amp;"),
            b'<' => append_escape!("&lt;"),
            b'>' => append_escape!("&gt;"),
            b'"' => append_escape!("&quot;"),
            _ => {}
        }
    }

    output.push_str(&str[start..]);
}

#[cfg(test)]
mod tests {
    use super::write_html_attrs;
    use crate::render::Writer;

    #[test]
    fn html_attrs_preserve_grouping_order_and_escaping_on_both_paths() {
        let small = vec![
            ("class".into(), "first".into()),
            ("id".into(), "one".into()),
            ("class".into(), "second".into()),
            ("style".into(), "color:<red>".into()),
            ("title".into(), "<&>".into()),
            ("style".into(), "display:block".into()),
            ("id".into(), "two".into()),
        ];
        let mut output = Writer::new();
        write_html_attrs(&mut output, &small, []);
        assert_eq!(
            output.finish(),
            " class=\"first second\" id=\"one\" id=\"two\" style=\"color:&lt;red&gt;;display:block\" title=\"&lt;&amp;&gt;\""
        );

        let mut large = small;
        large.extend([("data-a".into(), "a".into()), ("data-b".into(), "b".into())]);
        let mut output = Writer::new();
        write_html_attrs(&mut output, &large, []);
        assert_eq!(
            output.finish(),
            " class=\"first second\" id=\"one\" id=\"two\" style=\"color:&lt;red&gt;;display:block\" title=\"&lt;&amp;&gt;\" data-a=\"a\" data-b=\"b\""
        );
    }
}
