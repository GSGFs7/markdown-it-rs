//! GFM task list syntax (`- [ ] todo` and `- [x] done`).
//!
//! Renders disabled `<input type="checkbox">` markers and adds
//! `contains-task-list` / `task-list-item` classes to the list and items.
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::tasklist::add(&mut md);
//!
//! let html = md.render("- [ ] todo\n- [x] done");
//! assert!(html.contains(r#"class="task-list-item-checkbox" disabled=""#));
//! assert!(html.contains(r#"checked="""#));
//! ```

use crate::MarkdownIt;
use crate::document::{Document, HtmlAttributes, NodeId, Text};
use crate::parser::core::{CoreRule, CoreState};
use crate::plugins::cmark::block::list::{BulletList, ListItem, OrderedList};
use crate::plugins::cmark::block::paragraph::Paragraph;

// --- pub method ---

/// Register the task-list core rule and checkbox renderer.
pub fn add(md: &mut MarkdownIt) {
    md.add_renderer::<TaskListMarker, _>("html", TaskListMarkerRenderer);
    md.add_renderer::<TaskListMarker, _>("text", crate::render::EmptyRenderer);
    md.add_rule::<TaskListRule>()
        .after_named("inline")
        .after_named("footnote_tail")
        .before_named("sourcepos");
}

/// AST node for a leading `[ ]` / `[x]` task-list checkbox.
#[derive(Debug)]
pub struct TaskListMarker {
    /// Whether the task item is checked (`[x]` or `[X]`).
    pub checked: bool,
}

struct TaskListScanner;
impl TaskListScanner {
    /// find lenght
    fn marker_len(content: &str) -> Option<(bool, usize)> {
        // - [x] done
        // --^^^
        let is_checked = match content.as_bytes().get(..3)? {
            b"[ ]" => false,
            b"[x]" => true,
            b"[X]" => true,
            _ => return None,
        };

        // - [x] done
        // -----^  (has a white space?)
        match content.as_bytes().get(3) {
            Some(b' ' | b'\t') => Some((is_checked, 4)),
            None => Some((is_checked, 3)),
            // if not have a white space
            // it not a task list
            Some(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TaskItemPlan {
    list: NodeId,
    item: NodeId,
    text: NodeId,
    marker_target: NodeId,
    checked: bool,
    marker_len: usize,
    text_len: usize,
}

/// Converts task-list markers.
#[derive(Debug, Default)]
pub struct TaskListRule;

impl CoreRule for TaskListRule {
    const NAMES: &'static [&'static str] = &["extra::tasklist", "tasklist", "task_list"];

    fn run(&self, state: &mut CoreState<'_>) {
        process(state.document);
    }
}

/// Transform task-list markers in place.
pub fn process(document: &mut Document) {
    let mut plans = Vec::new();
    for list in document.subtree(document.root()) {
        let items = list.children();
        if items.is_empty() || !(list.is::<BulletList>() || list.is::<OrderedList>()) {
            continue;
        }
        for &item in items {
            if let Some(plan) = task_item_plan(document, list.id(), item) {
                plans.push(plan);
            }
        }
    }

    // Scan first: plans touch distinct leading text, so edits do not
    // invalidate later plans.
    let mut marked_list = None;
    for plan in plans {
        // Plans are grouped by list; merge the list class once.
        if marked_list != Some(plan.list) {
            add_class(
                document.node_mut(plan.list).attrs_mut(),
                "contains-task-list",
            );
            marked_list = Some(plan.list);
        }
        add_class(document.node_mut(plan.item).attrs_mut(), "task-list-item");

        if plan.marker_len != plan.text_len {
            document
                .value_mut::<Text>(plan.text)
                .expect("task marker text must remain a Text node")
                .content_mut()
                .replace_range(0..plan.marker_len, "");
            // Keep the parse-time srcmap even though it still covers the removed marker.
        }

        let marker = document.create_node(TaskListMarker {
            checked: plan.checked,
        });
        if plan.marker_len == plan.text_len && plan.marker_target == plan.text {
            document.replace_node(plan.text, marker);
        } else {
            document.insert_before(plan.marker_target, marker);
            if plan.marker_len == plan.text_len {
                document.remove_node(plan.text);
            }
        }
    }
}

// --- helper ---

// check if it is a task list item
fn task_item_plan(document: &Document, list: NodeId, item: NodeId) -> Option<TaskItemPlan> {
    let item_node = document.node(item);
    if !item_node.is::<ListItem>() {
        return None;
    }

    let first = *item_node.children().first()?;
    let first_node = document.node(first);
    // Loose list items wrap their content in a paragraph, compact ones do not.
    let (text, marker_target) = if first_node.is::<Paragraph>() {
        (*first_node.children().first()?, first)
    } else {
        (first, first)
    };
    let text_node = document.node(text);
    let text_value = text_node.cast::<Text>()?;
    let (checked, marker_len) = TaskListScanner::marker_len(text_value.as_str())?;

    Some(TaskItemPlan {
        list,
        item,
        text,
        marker_target,
        checked,
        marker_len,
        text_len: text_value.as_str().len(),
    })
}

fn add_class(attrs: &mut HtmlAttributes, class: &str) {
    let value = merged_class(attrs, class);
    if let Some(index) = attrs.iter().position(|(name, _)| name == "class") {
        attrs[index].1 = value;
        let mut seen = false;
        attrs.retain(|(name, _)| {
            if name != "class" {
                return true;
            }
            let keep = !seen;
            seen = true;
            keep
        });
    } else {
        attrs.push(("class".into(), value));
    }
}

fn merged_class(attrs: &HtmlAttributes, class: &str) -> String {
    let mut value = attrs
        .iter()
        .filter(|attribute| attribute.0 == "class")
        .map(|attribute| attribute.1.as_str())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !value.split_ascii_whitespace().any(|token| token == class) {
        if !value.is_empty() {
            value.push(' ');
        }
        value.push_str(class);
    }
    value
}

// render a checkbox `<input type="checkbox" ... />`
struct TaskListMarkerRenderer;
impl crate::render::NodeRenderer<TaskListMarker> for TaskListMarkerRenderer {
    fn render(
        &self,
        _: &crate::document::Node,
        marker: &TaskListMarker,
        context: &mut crate::render::RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        output.write_str(match (marker.checked, context.options().xhtml_out) {
            (false, false) => {
                r#"<input class="task-list-item-checkbox" disabled="" type="checkbox"> "#
            }
            (false, true) => {
                r#"<input class="task-list-item-checkbox" disabled="" type="checkbox" /> "#
            }
            (true, false) => {
                r#"<input class="task-list-item-checkbox" disabled="" type="checkbox" checked=""> "#
            }
            (true, true) => {
                r#"<input class="task-list-item-checkbox" disabled="" type="checkbox" checked="" /> "#
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(input: &str, expected: &str) {
        let mut md = MarkdownIt::new();
        add(&mut md);
        assert_eq!(md.render(input), expected);
    }
    #[test]
    fn unchecked_item() {
        run(
            "- [ ] todo",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\"> todo</li>\n</ul>\n",
        );
    }

    #[test]
    fn checked_item() {
        run(
            "- [x] done",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> done</li>\n</ul>\n",
        );
    }

    #[test]
    fn checked_item_uppercase_marker() {
        run(
            "- [X] done",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> done</li>\n</ul>\n",
        );
    }

    #[test]
    fn invalid_marker_text_is_not_a_task_item() {
        run("- ni hao", "<ul>\n<li>ni hao</li>\n</ul>\n");
        run("- [y] todo", "<ul>\n<li>[y] todo</li>\n</ul>\n");
        run("- abc", "<ul>\n<li>abc</li>\n</ul>\n");
    }

    #[test]
    fn marker_requires_space_or_line_end() {
        run("- [x]done", "<ul>\n<li>[x]done</li>\n</ul>\n");
    }

    #[test]
    fn marker_can_be_followed_by_tab() {
        run(
            "- [ ]\ttodo",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\"> todo</li>\n</ul>\n",
        );
    }

    #[test]
    fn empty_task_items() {
        run(
            "- [ ]",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\"> </li>\n</ul>\n",
        );
        run(
            "- [x]",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> </li>\n</ul>\n",
        );
    }

    #[test]
    fn ordered_list_items() {
        run(
            "1. [ ] todo",
            "<ol class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\"> todo</li>\n</ol>\n",
        );
        run(
            "3. [x] done",
            "<ol class=\"contains-task-list\" start=\"3\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> done</li>\n</ol>\n",
        );
    }

    #[test]
    fn mixed_task_and_plain_items() {
        run(
            "- [x] done\n- plain",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> done</li>\n<li>plain</li>\n</ul>\n",
        );
    }

    #[test]
    fn nested_task_list_marks_only_nested_list() {
        run(
            "- parent\n  - [x] child",
            "<ul>\n<li>parent\n<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> child</li>\n</ul>\n</li>\n</ul>\n",
        );
    }

    #[test]
    fn inline_nodes_after_marker_are_preserved() {
        run(
            "- [x] **done**",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\" checked=\"\"> <strong>done</strong></li>\n</ul>\n",
        );
    }

    #[test]
    fn loose_item() {
        run(
            "- [ ] todo\n\n  details",
            "<ul class=\"contains-task-list\">\n<li class=\"task-list-item\"><input class=\"task-list-item-checkbox\" disabled=\"\" type=\"checkbox\"> \n<p>todo</p>\n<p>details</p>\n</li>\n</ul>\n",
        );
    }

    #[test]
    fn not_at_start() {
        run("- a [x] task", "<ul>\n<li>a [x] task</li>\n</ul>\n");
    }

    #[test]
    fn direct_processing_merges_classes_without_changing_unrelated_attributes() {
        let md = MarkdownIt::new();
        let mut document = md.parse("- [x] done\n- ordinary");
        let list = document.children(document.root())[0];
        let items = document.children(list).to_vec();
        document.node_mut(list).attrs_mut().extend([
            ("data-before".into(), "list".into()),
            ("class".into(), "contains-task-list-extra".into()),
            ("class".into(), "theme".into()),
            ("id".into(), "list".into()),
        ]);
        document.node_mut(items[0]).attrs_mut().extend([
            ("id".into(), "task".into()),
            ("class".into(), "task-list-item".into()),
            ("class".into(), "extra".into()),
            ("data-after".into(), "item".into()),
        ]);
        document
            .node_mut(items[1])
            .attrs_mut()
            .push(("class".into(), "ordinary".into()));

        process(&mut document);

        assert_eq!(
            document.node(list).attrs(),
            &vec![
                ("data-before".into(), "list".into()),
                (
                    "class".into(),
                    "contains-task-list-extra theme contains-task-list".into()
                ),
                ("id".into(), "list".into()),
            ]
        );
        assert_eq!(
            document.node(items[0]).attrs(),
            &vec![
                ("id".into(), "task".into()),
                ("class".into(), "task-list-item extra".into()),
                ("data-after".into(), "item".into()),
            ]
        );
        assert_eq!(
            document.node(items[1]).attrs(),
            &vec![("class".into(), "ordinary".into())]
        );
    }

    #[test]
    fn direct_processing_is_idempotent_for_loose_nested_and_empty_items() {
        let mut md = MarkdownIt::new();
        let mut document = md.parse("- [ ]\n\n- [x] **done**\n\n  details\n\n  - [X] nested\n");
        add(&mut md);
        process(&mut document);
        let html = md.render_document(&document, "html");
        let text = md.render_document(&document, "text");
        let snapshot = format!("{document:?}");
        let markers = document
            .subtree(document.root())
            .filter(|node| node.children().is_empty() && node.is::<TaskListMarker>())
            .count();
        assert_eq!(markers, 3);
        assert_eq!(html.matches("type=\"checkbox\"").count(), 3);
        assert!(!text.contains("[ ]"));
        assert!(!text.contains("[x]"));
        assert!(!text.contains("[X]"));

        process(&mut document);

        assert_eq!(format!("{document:?}"), snapshot);
        assert_eq!(md.render_document(&document, "html"), html);
        assert_eq!(md.render_document(&document, "text"), text);
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn direct_processing_preserves_text_identity_and_original_source_map() {
        let md = MarkdownIt::new();
        let source = "- [x] 雪🦀";
        let mut document = md.parse(source);
        let list = document.children(document.root())[0];
        let item = document.children(list)[0];
        let text = document.children(item)[0];
        let (start, end) = document.node(text).srcmap().unwrap().get_byte_offsets();
        document
            .node_mut(text)
            .attrs_mut()
            .push(("data-kept".into(), "yes".into()));

        process(&mut document);

        assert_eq!(document.value::<Text>(text).unwrap().as_str(), "雪🦀");
        assert_eq!(document.node(text).attrs()[0].1, "yes");
        // The map is left as parsed; it is a hint and still covers the marker.
        let map = document.node(text).srcmap().unwrap().get_byte_offsets();
        assert_eq!(map, (start, end));
        assert_eq!(&source[map.0..map.1], "[x] 雪🦀");
        let marker = document.children(item)[0];
        assert!(document.node(marker).is::<TaskListMarker>());
        assert_eq!(document.parent(marker), Some(item));
        assert!(document.node(marker).srcmap().is_none());
        assert_eq!(document.children(item)[1], text);
    }
}
