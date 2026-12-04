use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::MarkdownIt;
use crate::parser::core::{CoreRule, CoreState};
use crate::plugin::transform_rule_mark;

#[test]
fn transform_runs_after_inline_and_can_rewrite_document() {
    use crate::document::Text;
    use crate::plugins::cmark::inline::emphasis::Em;

    let observed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&observed);
    let plugin = PluginSpec::new("prefix").transform("prefix", move |document, _md| {
        let paragraph = document.children(document.root())[0];
        let first = document.children(paragraph)[0];
        assert!(document.node(first).is::<Em>());
        flag.store(true, Ordering::SeqCst);

        let prefix = document.create_node(Text::new("> "));
        document.insert_before(first, prefix);
    });

    let md = MarkdownIt::builder().plugin(plugin).build();
    assert_eq!(md.render("*x*"), "<p>&gt; <em>x</em></p>\n");
    assert!(observed.load(Ordering::SeqCst));
}

#[test]
fn transform_order_follows_plugin_dependencies_and_namespaces_marks() {
    let order = Arc::new(Mutex::new(Vec::new()));

    let first_order = Arc::clone(&order);
    let first = PluginSpec::new("first").transform("run", move |_, _| {
        first_order.lock().unwrap().push("first");
    });

    let second_order = Arc::clone(&order);
    let second = PluginSpec::new("second")
        .transform("run", move |_, _| {
            second_order.lock().unwrap().push("second");
        })
        .after("first");

    let group = PluginSpec::new("group").with(second).with(first);
    let md = MarkdownIt::builder().plugin(group).build();
    md.parse("text");

    assert_eq!(*order.lock().unwrap(), ["first", "second"]);
}

#[test]
fn transform_does_not_require_the_inline_rule() {
    use crate::parser::inline::InlineParserRule;

    let ran = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ran);
    let plugin = PluginSpec::new("rewrite").transform("rewrite", move |_, _| {
        flag.store(true, Ordering::SeqCst);
    });

    let mut md = MarkdownIt::builder().plugin(plugin).build();
    md.remove_rule::<InlineParserRule>();
    md.parse("text");

    assert!(ran.load(Ordering::SeqCst));
}

#[test]
#[should_panic(expected = "was added more than once")]
fn duplicate_transform_names_in_one_plugin_panic() {
    let plugin = PluginSpec::new("duplicate")
        .transform("same", |_, _| {})
        .transform("same", |_, _| {});

    MarkdownIt::builder().plugin(plugin).build();
}

#[test]
fn transform_plugin_dependency_beats_late_core_ordering() {
    let order = Arc::new(Mutex::new(Vec::new()));

    let first_order = Arc::clone(&order);
    let first = PluginSpec::new("first").transform("run", move |_, _| {
        first_order.lock().unwrap().push("first");
    });

    let second_order = Arc::clone(&order);
    let second = PluginSpec::new("second")
        .transform("run", move |_, _| {
            second_order.lock().unwrap().push("second");
        })
        .after("first");

    let group = PluginSpec::new("group").with(second).with(first);
    let mut md = MarkdownIt::builder().plugin(group).build();

    struct Late(Arc<Mutex<Vec<&'static str>>>);
    impl CoreRule for Late {
        fn run(&self, _state: &mut CoreState<'_>) {
            self.0.lock().unwrap().push("late");
        }
    }

    // A rule registered after the transforms that must run before the first
    // transform used to be able to reorder the two transforms.
    md.add_rule_instance(Late(Arc::clone(&order)))
        .before_mark(transform_rule_mark("first", "run"));

    md.parse("text");

    assert_eq!(*order.lock().unwrap(), ["late", "first", "second"]);
}

#[test]
fn transform_order_preserves_indirect_dependencies_through_anchor_plugins() {
    let order = Arc::new(Mutex::new(Vec::new()));

    let first_order = Arc::clone(&order);
    let first = PluginSpec::new("first").transform("run", move |_, _| {
        first_order.lock().unwrap().push("first");
    });

    // This plugin has no transform, but it carries an ordering constraint
    // between `first` and `last`.
    let bridge = PluginSpec::new("bridge").after("first");

    let last_order = Arc::clone(&order);
    let last = PluginSpec::new("last")
        .transform("run", move |_, _| {
            last_order.lock().unwrap().push("last");
        })
        .after("bridge");

    struct Late(Arc<Mutex<Vec<&'static str>>>);
    impl CoreRule for Late {
        fn run(&self, _state: &mut CoreState<'_>) {
            self.0.lock().unwrap().push("late");
        }
    }

    let mut md = MarkdownIt::builder()
        .plugin(last)
        .plugin(bridge)
        .plugin(first)
        .build();
    md.add_rule_instance(Late(Arc::clone(&order)))
        .before_mark(transform_rule_mark("first", "run"));

    md.parse("text");

    assert_eq!(*order.lock().unwrap(), ["late", "first", "last"]);
}

#[test]
fn multiple_transforms_in_one_plugin_run_in_declaration_order() {
    let order = Arc::new(Mutex::new(Vec::new()));

    let first_order = Arc::clone(&order);
    let second_order = Arc::clone(&order);
    let plugin = PluginSpec::new("ordered")
        .transform("first", move |_, _| {
            first_order.lock().unwrap().push("first");
        })
        .transform("second", move |_, _| {
            second_order.lock().unwrap().push("second");
        });

    struct Late(Arc<Mutex<Vec<&'static str>>>);
    impl CoreRule for Late {
        fn run(&self, _state: &mut CoreState<'_>) {
            self.0.lock().unwrap().push("late");
        }
    }

    let mut md = MarkdownIt::builder().plugin(plugin).build();
    md.add_rule_instance(Late(Arc::clone(&order)))
        .before_mark(transform_rule_mark("ordered", "first"));
    md.parse("text");

    assert_eq!(*order.lock().unwrap(), ["late", "first", "second"]);
}

#[test]
fn transform_identities_are_unambiguous_when_names_contain_colons() {
    assert_ne!(
        transform_rule_mark("a:b", "c"),
        transform_rule_mark("a", "b:c")
    );

    let seen = Arc::new(Mutex::new(Vec::new()));

    let first_seen = Arc::clone(&seen);
    let first = PluginSpec::new("a:b").transform("c", move |_, _| {
        first_seen.lock().unwrap().push("a:b/c");
    });

    let second_seen = Arc::clone(&seen);
    let second = PluginSpec::new("a").transform("b:c", move |_, _| {
        second_seen.lock().unwrap().push("a/b:c");
    });

    let md = MarkdownIt::builder().plugin(first).plugin(second).build();
    md.parse("text");

    assert_eq!(*seen.lock().unwrap(), ["a:b/c", "a/b:c"]);
}

#[test]
fn transform_group_dependency_covers_child_plugins() {
    let order = Arc::new(Mutex::new(Vec::new()));

    let first_order = Arc::clone(&order);
    let first = PluginSpec::new("first").transform("run", move |_, _| {
        first_order.lock().unwrap().push("first");
    });

    let second_order = Arc::clone(&order);
    let second = PluginSpec::new("second")
        .transform("run", move |_, _| {
            second_order.lock().unwrap().push("second");
        })
        .after("group");

    let group = PluginSpec::new("group").with(first);
    let root = PluginSpec::new("root").with(group).with(second);
    let mut md = MarkdownIt::builder().plugin(root).build();

    struct Late(Arc<Mutex<Vec<&'static str>>>);
    impl CoreRule for Late {
        fn run(&self, _state: &mut CoreState<'_>) {
            self.0.lock().unwrap().push("late");
        }
    }

    md.add_rule_instance(Late(Arc::clone(&order)))
        .before_mark(transform_rule_mark("first", "run"));

    md.parse("text");

    assert_eq!(*order.lock().unwrap(), ["late", "first", "second"]);
}
