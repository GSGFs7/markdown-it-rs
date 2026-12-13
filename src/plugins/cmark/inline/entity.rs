//! Entity and numeric character references
//!
//! `&#123;`, `&#xAF;`, `&quot;`
//!
//! <https://spec.commonmark.org/0.30/#entity-and-numeric-character-references>
use crate::MarkdownIt;
use crate::common::utils::{get_entity_from_str, is_valid_entity_code};
use crate::document::{NodeId, TextSpecial};
use crate::parser::inline::{InlineRule, InlineState};

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_pair_probe_reusable_rule::<EntityScanner>();
}

enum EntityValue {
    Character(char),
    Named(&'static str),
}

struct EntityMatch {
    len: usize,
    value: EntityValue,
}

#[inline]
fn hex_digit_value(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a' + 10) as u32),
        b'A'..=b'F' => Some((byte - b'A' + 10) as u32),
        _ => None,
    }
}

fn scan_entity(src: &str) -> Option<EntityMatch> {
    let bytes = src.as_bytes();
    if bytes.len() < 4 || bytes[0] != b'&' {
        return None;
    }

    if bytes[1] == b'#' {
        let (code, end) = if matches!(bytes[2], b'x' | b'X') {
            // hexadecimal entity
            let mut code = 0u32;
            let mut i = 3;
            let limit = bytes.len().min(3 + 6);
            while i < limit {
                let Some(digit) = hex_digit_value(bytes[i]) else {
                    break;
                };
                code = (code << 4) | digit;
                i += 1;
            }
            if i == 3 || bytes.get(i) != Some(&b';') {
                return None;
            }
            (code, i + 1)
        } else {
            // decimal entity
            let mut code = 0u32;
            let mut i = 2;
            let limit = bytes.len().min(2 + 7);
            while i < limit && bytes[i].is_ascii_digit() {
                code = code * 10 + (bytes[i] - b'0') as u32;
                i += 1;
            }
            if i == 2 || bytes.get(i) != Some(&b';') {
                return None;
            }
            (code, i + 1)
        };

        let value = if is_valid_entity_code(code) {
            char::from_u32(code)?
        } else {
            '\u{FFFD}'
        };
        Some(EntityMatch {
            len: end,
            value: EntityValue::Character(value),
        })
    } else if bytes[1].is_ascii_alphabetic() {
        // named entityF
        let mut i = 2;
        let limit = bytes.len().min(2 + 31);
        while i < limit && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        if i == 2 || bytes.get(i) != Some(&b';') {
            return None;
        }
        let end = i + 1;
        Some(EntityMatch {
            len: end,
            value: EntityValue::Named(get_entity_from_str(&src[..end])?),
        })
    } else {
        None
    }
}

#[doc(hidden)]
pub struct EntityScanner;

impl EntityScanner {
    fn parse(src: &str) -> Option<(TextSpecial, usize)> {
        let matched = scan_entity(src)?;
        let mut buf = [0u8; 4];
        let content = match matched.value {
            EntityValue::Character(ch) => ch.encode_utf8(&mut buf),
            EntityValue::Named(value) => value,
        };
        Some((
            TextSpecial::from_strs(content, &src[..matched.len], "entity"),
            matched.len,
        ))
    }
}

impl InlineRule for EntityScanner {
    const MARKER: char = '&';
    const NAMES: &'static [&'static str] = &["entity"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        match scan_entity(context.remaining()) {
            Some(matched) => Some(matched.len),
            None => None,
        }
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (entity, len) = Self::parse(&state.src[state.pos..state.pos_max])?;
        Some((Some(state.document.create_node(entity)), len))
    }
}

#[cfg(test)]
mod tests {
    use super::{EntityValue, scan_entity};

    #[test]
    fn scans_numeric_and_named_entity_boundaries() {
        // Decimal: 1..=7 digits; 8 digits rejected.
        assert!(matches!(
            scan_entity("&#0;"),
            Some(m) if m.len == 4 && matches!(m.value, EntityValue::Character('\u{FFFD}'))
        ));
        assert!(matches!(
            scan_entity("&#65;x"),
            Some(m) if m.len == 5 && matches!(m.value, EntityValue::Character('A'))
        ));
        assert!(matches!(
            scan_entity("&#0000065;"),
            Some(m) if m.len == 10 && matches!(m.value, EntityValue::Character('A'))
        ));
        assert!(scan_entity("&#00000065;").is_none());
        assert!(scan_entity("&#;").is_none());
        assert!(scan_entity("&#65").is_none());

        // Hex: 1..=6 digits; 7 digits rejected.
        assert!(matches!(
            scan_entity("&#x41;"),
            Some(m) if m.len == 6 && matches!(m.value, EntityValue::Character('A'))
        ));
        assert!(matches!(
            scan_entity("&#X000041;"),
            Some(m) if m.len == 10 && matches!(m.value, EntityValue::Character('A'))
        ));
        assert!(scan_entity("&#x0000041;").is_none());
        assert!(scan_entity("&#x;").is_none());
        assert!(scan_entity("&#x4g;").is_none());

        // Named: 2..=32 ASCII alnum starting with alpha.
        assert!(matches!(
            scan_entity("&lt;"),
            Some(m) if m.len == 4 && matches!(m.value, EntityValue::Named("<"))
        ));
        assert!(matches!(
            scan_entity("&CounterClockwiseContourIntegral;"),
            Some(m) if m.len == 33 && matches!(m.value, EntityValue::Named("\u{2233}"))
        ));
        assert!(scan_entity("&a;").is_none());
        assert!(scan_entity("&1a;").is_none());
        assert!(scan_entity("&lt").is_none());
    }
}
