# markdown-it-rs

A Markdown parser for Rust with a typed, mutable syntax tree and a plugin API for defining custom syntax.

Try the [browser demo](https://gsgfs7.github.io/markdown-it-rs/) or read the [API documentation on docs.rs](https://docs.rs/markdown-it-rs/1.0.0-rc.1).

## Features

- 100% CommonMark compatible & 100% markdown-it.js-compatible HTML rendering
- Mutable, typed AST
- Everything is a plugin
- Optional source maps for parsed nodes
- Declarative plugin API and extensible core, block, and inline rule chains
- Experimental [reStructuredText plugin](crates/markdown-it-rs-rst/README.rst) built entirely on public parser APIs

## Quick start

Add the crate (imported in Rust as `markdown_it`):

```sh
cargo add markdown-it-rs@1.0.0-rc.1
```

`MarkdownIt::new()` uses the markdown-it.js default preset (use `MarkdownIt::with_preset` for `CommonMark`, `Zero`, or a custom preset):

```rust
use markdown_it::MarkdownIt;

fn main() {
    let md = MarkdownIt::new();
    let html = md.render("Hello **world**!");

    assert_eq!(html, "<p>Hello <strong>world</strong>!</p>\n");
}
```

Assembling your own Rust Markdown dialect:

```rust
use markdown_it::MarkdownIt;
use markdown_it::plugins::{cmark, extra};

fn main() {
    let mut md = MarkdownIt::empty();
    cmark::add(&mut md);
    extra::tables::add(&mut md);
    extra::tasklist::add(&mut md);
    extra::footnote::add(&mut md);
    // ...
}
```

## Plugin API

You can add plugins to it using a declarative high-level API.

```rust
use markdown_it::MarkdownIt;
use markdown_it::plugin::{EscapePolicy, PairOptions, PluginSpec};

#[derive(Debug)]
struct Spoiler;

fn spoiler() -> PluginSpec {
    let options = PairOptions::new("||", "||")
        .escape(EscapePolicy::Backslash)
        .allow_empty(false);

    PluginSpec::new("spoiler")
        .inline_container::<Spoiler>()
        .marker('|') // tell the parser to pull up this plugin when encounter this
        .parse(move |cx| {
            cx.consume_part(&options)?; // find "||" pair, and advance cursor
            Some(Spoiler)
        })
        .render_html(|_, html| {
            let children = html.render_children();
            html.element("span").class("spoiler").raw(children);
        })
        .finish()
}

let md = MarkdownIt::builder().plugin(spoiler()).build();
let html = md.render("The answer is ||**42**||.");

assert_eq!(
    html,
    "<p>The answer is <span class=\"spoiler\"><strong>42</strong></span>.</p>\n"
);
```

See the `examples/ferris` folder for a detailed guide to the markdown-it style low-level rule API (Core / Inline / Block), or [the 0.7 to 1.0 migration guide](doc/migration-0.7-to-1.0.md) if you are upgrading from 0.7.

## Security & untrusted Markdown

- `MarkdownIt::new()` (`Preset::MarkdownItDefault`) escapes raw HTML by default.
- `Preset::CommonMark` and `plugins::html::add` enable raw HTML passthrough, and `plugins::directives` escapes attribute values without sanitizing URLs or HTML.
- When rendering untrusted input with raw HTML or custom renderers enabled, sanitize the generated HTML (for example with [`ammonia`](https://github.com/rust-ammonia/ammonia)) before displaying it.

## Performance

End-to-end Markdown-to-HTML throughput in MiB/s across 121 documents with raw HTML enabled.
Higher is better. Geomean values above 1× favor `markdown-it-rs`.

<!-- benchmark:start -->
| Engine                | README |  Docs | Articles | Multilingual |  Spec |   Geomean |
| --------------------- | -----: | ----: | -------: | -----------: | ----: | --------: |
| **markdown-it-rs**    |  102.0 | 148.9 |    107.6 |        279.8 | 159.7 | **1.00×** |
| pulldown-cmark (Rust) |  198.4 | 234.7 |    186.1 |        442.3 | 228.9 |     0.61× |
| md4c (C)              |  185.4 | 260.2 |    189.0 |        397.7 | 180.4 |     0.65× |
| cmark (C)             |  118.0 | 128.8 |    108.9 |        233.0 | 113.2 |     1.11× |
| comrak (Rust)         |  109.6 | 126.2 |     97.5 |        240.8 | 101.3 |     1.17× |
| Markdig (C#)          |  104.9 | 139.6 |     96.4 |        275.4 |  79.3 |     1.19× |
| goldmark (Go)         |   50.4 |  51.9 |     50.7 |         87.4 |  61.9 |     2.52× |
| Marked (JS)           |   21.2 |  29.8 |     20.2 |         46.2 |  29.7 |     5.30× |
| markdown-it (JS)      |   16.1 |  27.5 |     17.7 |         42.5 |  26.4 |     6.08× |
| markdown-rs (Rust)    |    7.4 |   8.1 |      7.3 |         10.9 |   3.8 |    20.96× |
<!-- benchmark:end -->

[Methodology, engine configurations and how to run](benchmarks/README.md)

## Related projects

- [markdown-it.js](https://github.com/markdown-it/markdown-it) — the JavaScript
  reference implementation for this project, with a large ecosystem of
  existing plugins.
- [Docutils](https://docutils.sourceforge.io/) — a Python toolkit that converts
  reStructuredText to HTML, LaTeX, and other formats. Its HTML output is used
  in the RST plugin's differential tests.
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) — a very
  fast Rust CommonMark parser with a pull-style event API.
- [comrak](https://github.com/kivikakk/comrak) — a Rust port of `cmark-gfm`
  with AST access and GitHub-Flavored Markdown extensions.
- [markdown-rs](https://github.com/wooorm/markdown-rs) — a Rust CommonMark
  parser with mdast support and GFM extensions.
- [html5ever](https://github.com/servo/html5ever) — an HTML5 parser that can
  be paired with a DOM implementation for tree-based traversal and rewriting.
- [ammonia](https://github.com/rust-ammonia/ammonia) — an HTML sanitizer for
  Rust. Useful when raw HTML is enabled and output is untrusted.
- [lol-html](https://github.com/cloudflare/lol-html) — a streaming HTML parser
  and rewriter, useful for transforming rendered HTML without a full DOM.
- [limn-hl](https://crates.io/crates/limn-hl) — HTML code highlighting via
  `plugins::extra::limn` with the `limn` feature.
- [syntect](https://github.com/trishume/syntect) — the syntax highlighting
  engine used by `plugins::extra::syntect`.
- [katex-rs](https://github.com/katex-rs/katex-rs) — a Rust KaTeX
  implementation used by `plugins::extra::math` with the `katex` feature.

## License

Licensed under [MIT](LICENSE). See [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES) for third-party notices.

This project is a fork of [markdown-it-rust/markdown-it](https://github.com/markdown-it-rust/markdown-it).
