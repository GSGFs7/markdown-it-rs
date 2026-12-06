//! Post-inline directive transforms: `.. class::`, `.. default-role::`,
//! `.. role::`, internal `TargetAnchor`, and `InlineTarget` registration.

use markdown_it::MarkdownIt;
use markdown_it::document::{NodeId, StructuralEvent};
use markdown_it::parser::core::{CoreRule, CoreState};

use super::references::ReferenceResolver;
use super::substitutions::SubstitutionExpander;
use crate::block::explicit::{DefaultRoleSwitch, PendingClass, TargetAnchor};
use crate::block::section::Section;
use crate::inline::role_or_ref::{InlineTarget, RstRole};
use crate::options::{DynamicRoleMap, RoleRegistry, RstOptions, TargetMap, slugify};

/// Core rule applying `.. class::`, `.. default-role::`, `.. role::`,
/// `TargetAnchor`, and `InlineTarget` definitions.
#[derive(Default)]
pub struct DirectivePostProcessor;

fn apply_container_markers(
    document: &mut markdown_it::document::Document,
    parent: NodeId,
    targets: &mut TargetMap,
) {
    let children = document.children(parent).to_vec();
    let mut pending_classes: Vec<String> = Vec::new();
    let mut pending_anchors: Vec<String> = Vec::new();
    let mut to_remove: Vec<NodeId> = Vec::new();

    for child in children {
        if let Some(cls) = document.value::<PendingClass>(child) {
            pending_classes.push(cls.classes.clone());
            to_remove.push(child);
            continue;
        }
        if let Some(anchor) = document.value::<TargetAnchor>(child) {
            if !targets.has_defined(&anchor.name) {
                pending_anchors.push(anchor.name.clone());
            }
            to_remove.push(child);
            continue;
        }
        if document.value::<DefaultRoleSwitch>(child).is_some() {
            continue;
        }

        if !pending_classes.is_empty() {
            let joined = pending_classes.join(" ");
            pending_classes.clear();
            document
                .node_mut(child)
                .attrs_mut()
                .push(("class".into(), joined));
        }

        if !pending_anchors.is_empty() {
            let existing_id = document
                .value::<Section>(child)
                .map(|sec| sec.id.clone())
                .filter(|id| !id.is_empty())
                .or_else(|| {
                    document
                        .node(child)
                        .attrs()
                        .iter()
                        .find(|(k, _)| k == "id")
                        .map(|(_, v)| v.clone())
                });

            let target_id = if let Some(id) = existing_id {
                id
            } else {
                let id = slugify(&pending_anchors[0]);
                if !id.is_empty() {
                    document
                        .node_mut(child)
                        .attrs_mut()
                        .push(("id".into(), id.clone()));
                }
                id
            };

            if !target_id.is_empty() {
                let frag = format!("#{target_id}");
                for name in pending_anchors.drain(..) {
                    targets.define_explicit(&name, frag.clone());
                }
            } else {
                pending_anchors.clear();
            }
        }

        if !document.children(child).is_empty() {
            apply_container_markers(document, child, targets);
        }
    }

    for id in to_remove {
        document.remove_node(id);
    }
}

impl CoreRule for DirectivePostProcessor {
    const NAMES: &'static [&'static str] = &["rst_directive_postprocess"];

    fn run(&self, state: &mut CoreState<'_>) {
        let base_default_role = state
            .markdown_it()
            .ext
            .get::<RstOptions>()
            .map_or_else(|| "title-reference".to_owned(), |o| o.default_role.clone());
        let md = state.markdown_it();

        // 1. Apply `.. class::` and `TargetAnchor` to following sibling blocks.
        let root = state.document.root();
        state.with_root_ext(|document, root_ext| {
            let targets = root_ext.get_or_insert_default::<TargetMap>();
            apply_container_markers(document, root, targets);
        });

        // 2. Register `InlineTarget`, apply `.. default-role::` switches in source order,
        //    and resolve `.. role:: custom(base)` inheritance.
        let mut active_default = base_default_role.clone();
        let mut switches_to_remove: Vec<NodeId> = Vec::new();
        let mut inline_targets: Vec<(String, String)> = Vec::new();
        let mut role_updates: Vec<(NodeId, String)> = Vec::new();

        for event in state.document.events(root) {
            if let StructuralEvent::Leaf(node) | StructuralEvent::Enter(node) = event {
                if let Some(sw) = node.cast::<DefaultRoleSwitch>() {
                    active_default = sw.role.clone().unwrap_or_else(|| base_default_role.clone());
                    switches_to_remove.push(node.id());
                } else if let Some(target) = node.cast::<InlineTarget>() {
                    if !target.id.is_empty() {
                        inline_targets.push((target.text.clone(), format!("#{}", target.id)));
                    }
                } else if let Some(role) = node.cast::<RstRole>() {
                    let resolved_name = if role.is_default {
                        active_default.clone()
                    } else {
                        role.role.clone()
                    };
                    role_updates.push((node.id(), resolved_name));
                }
            }
        }

        for id in switches_to_remove {
            state.document.remove_node(id);
        }

        state.with_root_ext(|document, root_ext| {
            if !inline_targets.is_empty() {
                let targets = root_ext.get_or_insert_default::<TargetMap>();
                for (name, frag) in inline_targets {
                    targets.define_explicit(&name, frag);
                }
            }

            let dynamic_roles = root_ext.get::<DynamicRoleMap>();
            let registry = md.ext.get::<RoleRegistry>();
            let raw_enabled = md.ext.get::<RstOptions>().is_some_and(|o| o.raw_enabled);
            for (id, mut role_name) in role_updates {
                let mut extra_class: Option<String> = None;
                let mut raw_format: Option<String> = None;
                if let Some(dyn_map) = dynamic_roles
                    && let Some(derived) = dyn_map.get(&role_name)
                {
                    role_name = derived.base.clone();
                    extra_class = Some(derived.class.clone());
                    if raw_enabled {
                        raw_format = derived.format.clone();
                    }
                }
                let custom_renderer = registry.and_then(|r| r.get(&role_name)).cloned();
                if let Some(role) = document.value_mut::<RstRole>(id) {
                    role.role = role_name;
                    if extra_class.is_some() {
                        role.extra_class = extra_class;
                    }
                    if raw_format.is_some() {
                        role.raw_format = raw_format;
                    }
                    role.custom_renderer = custom_renderer;
                }
            }
        });
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<DirectivePostProcessor>()
        .after::<SubstitutionExpander>()
        .before::<ReferenceResolver>();
}
