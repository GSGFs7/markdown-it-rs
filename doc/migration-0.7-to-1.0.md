# Migrating from `markdown-it-rs` 0.7 to 1.0

`markdown-it-rs` 1.0 replaces the recursive tree AST from 0.7 with an arena-backed `Document + NodeId` model, decouples rendering into a format-based `RendererRegistry`, introduces presets and a declarative `PluginSpec` API, and tightens visibility boundaries around parser internals.

This guide is organized by usage level—read the sections that apply to you:

1. [Feature flags and crate-root exports](#1-feature-flags-and-crate-root-exports)
2. [Parsing and rendering (everyday users)](#2-parsing-and-rendering-everyday-users)
3. [Traversing, reading, and editing the AST](#3-traversing-reading-and-editing-the-ast)
4. [Authoring plugins (L1 declarative & L2 low-level)](#4-authoring-plugins-l1-declarative--l2-low-level)
5. [Module relocation quick reference](#5-module-relocation-quick-reference)

---

## 1. Feature flags and crate-root exports

### Cargo features

| Feature | 0.7 | 1.0 | Notes |
| --- | --- | --- | --- |
| `linkify` | default | default | Unchanged. |
| `syntect` | **default** | **opt-in** | Add `features = ["syntect"]` explicitly if you use `plugins::extra::syntect`. |
| `sourcemap` | always on | **opt-in** | Enable `features = ["sourcemap"]` for `common::sourcemap`, `Node::srcmap()`, and `plugins::sourcepos`. |
| `katex` | opt-in | opt-in | Unchanged (upgraded to `katex-rs` 0.4). |
| `cli` | opt-in | opt-in | Unchanged. |

### Crate-root exports

In 0.7, `Node`, `NodeValue`, and `Renderer` were re-exported at the crate root. In 1.0, only `MarkdownIt` is re-exported at the crate root:

```rust
// 0.7
use markdown_it::{MarkdownIt, Node, NodeValue, Renderer};

// 1.0
use markdown_it::MarkdownIt;
use markdown_it::document::{Document, Node, NodeId, NodeValue};
use markdown_it::render::NodeRenderer;
```

### Removed `plugins::extra::add`

The catch-all `plugins::extra::add(&mut md)` helper has been removed. Enable only the extra plugins you need:

```rust
// 0.7
let md = &mut markdown_it::MarkdownIt::new();
markdown_it::plugins::cmark::add(md);
markdown_it::plugins::extra::add(md);

// 1.0
use markdown_it::MarkdownIt;
use markdown_it::plugins::extra;

// MarkdownIt::new() already includes CommonMark + tables + strikethrough.
let mut md = MarkdownIt::new();
extra::tasklist::add(&mut md);
extra::footnote::add(&mut md);
extra::mark::add(&mut md);
extra::smartquotes::add(&mut md);
extra::typographer::add(&mut md);
```

---

## 2. Parsing and rendering (everyday users)

### `MarkdownIt::new()` vs `MarkdownIt::empty()` vs `MarkdownIt::with_preset(...)`

In 0.7, `MarkdownIt::new()` created an empty parser with no syntax installed. In 1.0, `MarkdownIt::new()` uses `Preset::MarkdownItDefault` (CommonMark + tables + strikethrough, raw HTML **disabled**, `max_nesting = 100`).

```rust
// 0.7
let md = &mut markdown_it::MarkdownIt::new();
markdown_it::plugins::cmark::add(md);
let html = md.parse("Hello **world**!").render();

// 1.0 (default preset: CommonMark + tables + strikethrough, HTML escaped)
let md = markdown_it::MarkdownIt::new();
let html = md.render("Hello **world**!");

// 1.0 (strict CommonMark with raw HTML enabled, xhtml_out = true, max_nesting = 20)
let md = markdown_it::MarkdownIt::with_preset(markdown_it::presets::Preset::CommonMark);
let html = md.render("Hello **world**!");

// 1.0 (empty parser for manual rule selection)
let mut md = markdown_it::MarkdownIt::empty();
markdown_it::plugins::cmark::add(&mut md);
```

You can also pass a closure to `MarkdownIt::with_preset` or use `MarkdownIt::builder()`:

```rust
use markdown_it::render::RenderOptions;
use markdown_it::{MarkdownIt, plugins};

let md = MarkdownIt::builder()
    .configure(plugins::html::add)
    .configure(plugins::extra::tasklist::add)
    .render_options(RenderOptions::new().with_breaks(true))
    .build();
```

### Rendering API and `RenderOptions`

`Node::render()` and `Node::xrender()` have been replaced by methods on `MarkdownIt` and `RenderOptions`:

| 0.7 | 1.0 |
| --- | --- |
| `md.parse(src).render()` | `md.render(src)` |
| `md.parse(src).xrender()` | Set `md.render_options.xhtml_out = true`, then `md.render(src)` |
| `node.render()` on an existing AST | `md.render_document(&doc, "html")` (also supports `"text"`, `"debug"`) |
| *(new)* | `md.parse_inline(src)` / `md.render_inline(src)` (no `<p>` wrapper) |
| `CodeFence.lang_prefix` | `md.render_options.lang_prefix` (`RenderOptions::with_lang_prefix("lang-")`) |

### NUL normalization

Input NUL bytes (`\0`) are now replaced with U+FFFD (`\u{FFFD}`) before parsing, matching `markdown-it.js`. `CoreState::source`, `Document::source_len()`, and byte source maps all refer to the normalized text.

---

## 3. Traversing, reading, and editing the AST

### Arena `Document` + `NodeId`

`MarkdownIt::parse` now returns a `Document` owning all nodes in a generational arena, addressed by `NodeId`:

```rust
// 0.7
let ast = md.parse("Hello *world*");
ast.walk(|node, depth| {
    if let Some(text) = node.cast::<markdown_it::parser::inline::Text>() {
        println!("{depth}: {}", text.content);
    }
});

// 1.0
use markdown_it::document::Text;

let doc = md.parse("Hello *world*");
for (node, depth) in doc.subtree_with_depth(doc.root()) {
    if let Some(text) = node.cast::<Text>() {
        println!("{depth}: {}", text.as_str());
    }
}
```

Key traversal and access methods on `Document`:

- `doc.root() -> NodeId`
- `doc.node(id) -> &Node` / `doc.get_node(id) -> Option<&Node>` (non-panicking check)
- `doc.parent(id) -> Option<NodeId>` / `doc.children(id) -> &[NodeId]`
- `doc.value::<T>(id) -> Option<&T>` / `doc.value_mut::<T>(id) -> Option<&mut T>`
- `doc.text(id) -> Option<&str>` (for built-in `Text` nodes)
- `doc.subtree(root)` — preorder iterator of `&Node`
- `doc.subtree_with_depth(root)` — preorder iterator of `(&Node, usize)`
- `doc.walk(root, |id| ...)` — callback preorder walk yielding `NodeId`
- `doc.events(root)` — balanced `StructuralEvent::{Enter, Leaf, Exit}` stream (recommended for nested style tracking and native UI rendering)
- `doc.text_events(...)` — character-level text projection

### Encapsulated built-in payloads

Built-in text fields (`Text.content`, `TextSpecial.content`, `CodeBlock.content`, `CodeFence.content`, `HtmlBlock.content`, `HtmlInline.content`, `MathBlock.content`, `MathInline.content`, `FrontMatter.content`) are now private to allow internal storage optimizations (such as 24-byte SSO) without breaking semver.

Use their constructors and accessors instead:

- `Text::new(...)`, `Text::as_str()`, `Text::set_content(...)` (or `doc.text(id)`)
- `TextSpecial::new(...)`, `TextSpecial::content()`, `TextSpecial::markup()`, `TextSpecial::info()`
- `CodeBlock::as_str()` / `CodeFence::as_str()` / `HtmlBlock::as_str()` / `HtmlInline::as_str()` / `MathBlock::as_str()` / `MathInline::as_str()`
- `Image::new(url, title)` replaces `Image { url, title }` literals; `url` and `title` remain public, and struct patterns can use `..`.
- `Document` no longer retains a copy of the source `Arc<str>` (use `doc.source_len()`).

Parsed images retain their original Markdown label privately for smart quotes. Update `url` or `title` in place through `doc.value_mut::<Image>(id)` to preserve that context; replacing the payload with `Image::new(...)` discards it. HTML rendering always derives alt text from the current children.

### Source maps are best-effort hints

When the `sourcemap` feature is enabled, `Node::srcmap()` returns `Option<SourcePos>` as an unvalidated best-effort hint. Consumers slicing source text should pass the normalized `source: &str` and validate with `source.get(start..end)`.

### Editing documents

Structural edits operate directly on `Document` (e.g., `create_node`, `push_child`, `insert_before`, `insert_after`, `remove_node`, `replace_node`, `wrap_children`, `replace_children`, `take_children`, `discard_node`). Deferred text, attribute, source map, and payload-type edits use `document::edit::EditBatch`:

```rust
use markdown_it::MarkdownIt;
use markdown_it::document::edit::EditBatch;
use markdown_it::plugins::cmark::block::heading::ATXHeading;

let md = MarkdownIt::new();
let mut doc = md.parse("# Hello");

let mut batch = EditBatch::new();
for node in doc.subtree(doc.root()) {
    if node.is::<ATXHeading>() {
        batch.set_attribute(node.id(), "class", "title");
    }
}
batch.commit(&mut doc);
```

### Attributes and `NodeValue`

- **`NodeValue` is blanket-implemented** for any `Debug + Send + Sync + 'static` type. Delete manual `impl NodeValue for MyNode {}` blocks (and `NodeValue::render` methods—rendering now lives on `NodeRenderer<T>`).
- **HTML attribute names** (`HtmlAttributes`) are now owned `String`s (`Vec<(String, String)>`) rather than `&'static str`.
- **Newly exposed AST nodes**: `plugins::extra::footnote::{FootnoteReference, FootnoteSection, FootnoteItem, FootnoteBackref}` and `plugins::extra::math::{MathBlock, MathInline}` are now public read-only AST node types, and `plugins::extra::tables::ColumnAlignment` implements `PartialEq, Eq`.

---

## 4. Authoring plugins (L1 declarative & L2 low-level)

1.0 splits plugin APIs into two supported tiers:

- **L1 (recommended for most plugins)**: `plugin::PluginSpec` and `MarkdownIt::builder()`.
- **L2 (advanced / custom dialects)**: `parser::core::CoreRule`, `parser::block::BlockRule`, `parser::inline::InlineRule`, `render::NodeRenderer`, and documented methods on `CoreState` / `BlockState` / `InlineState`.

### L1: Declarative plugins with `PluginSpec`

Most custom syntax no longer needs low-level rule structs or `NodeValue::render`:

```rust
use markdown_it::MarkdownIt;
use markdown_it::plugin::{PairOptions, PluginSpec};

#[derive(Debug)]
struct Spoiler;

let pair = PairOptions::new("||", "||").allow_empty(false);
let spoiler = PluginSpec::new("spoiler")
    .inline_container::<Spoiler>()
    .marker('|')
    .parse(move |cx| {
        cx.consume_part(&pair)?;
        Some(Spoiler)
    })
    .render_html(|_, html| {
        let children = html.render_children();
        html.element("span").class("spoiler").raw(children);
    })
    .finish();

let md = MarkdownIt::builder().plugin(spoiler).build();
```

`PluginSpec` supports `.inline_leaf`, `.inline_container`, `.inline_pair`, `.block_leaf`, `.block_container`, `.transform`, dependency ordering (`.before` / `.after` / `.require`), and `.ast_only()` for AST-only plugins that do not emit HTML/text.

### L2: Low-level rule and renderer changes

1. **Separate rendering from `NodeValue`**: implement `render::NodeRenderer<T>` and register it with `md.add_renderer::<T, _>("html", MyRenderer)`. Later registrations for the same `(T, format)` override earlier ones (allowing built-in renderers to be overridden).
2. **State field encapsulation**: `CoreState`, `BlockState`, and `InlineState` expose only `document` as a public field; other state (source slices, line offsets, cursor position, nesting depth, shared extensions) is accessed through documented methods.
3. **Rule registration & `has_rule`**: `has_rule` now takes `&self` instead of `&mut self`. `InlineRule::check` must be deterministic for a given window and parser context.
4. **Unified extension sets**: custom extension types stored in `NodeExtSet` / `MarkdownItExtSet` / `RootExtSet` no longer require separate per-set marker traits (`NodeExt`, `MarkdownItExt`, `RootExt`).
5. **Non-exhaustive types**: extensible option structs and enums (`Preset`, `RenderOptions`, etc.) are marked `#[non_exhaustive]`.
6. **Examples**: see [`examples/plugin-authoring`](../examples/plugin-authoring/main.rs) for L1 + L2 examples and [`examples/ferris`](../examples/ferris/main.rs) for minimal L2 core/block/inline rules.

---

## 5. Module relocation quick reference

| 0.7 path | 1.0 path |
| --- | --- |
| `markdown_it::{Node, NodeValue}` | `markdown_it::document::{Document, Node, NodeId, NodeValue}` |
| `markdown_it::Renderer` | `markdown_it::render::{NodeRenderer, RenderContext, Writer}` |
| `markdown_it::parser::inline::{Text, TextSpecial}` | `markdown_it::document::{Text, TextSpecial}` |
| `markdown_it::parser::core::Root` | `markdown_it::document::Root` |
| `markdown_it::parser::extset` | `markdown_it::common::extset` |
| `markdown_it::parser::linkfmt` | `markdown_it::links` |
| `markdown_it::plugins::cmark::block::reference::ReferenceMap` | `markdown_it::reference::ReferenceMap` |
| `markdown_it::common::utils::escape_html` | `markdown_it::render::escape_html` |
| `markdown_it::generics::*` | `markdown_it::plugin::PluginSpec` / `markdown_it::parser::inline::helpers::*` |
| `markdown_it::examples::*` | Removed from library crate (see repository `examples/`) |
| `markdown_it::plugins::extra::add` | Removed; add individual plugins under `markdown_it::plugins::extra::*` |
