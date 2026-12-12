# markdown-it-rs

A Markdown parser for Rust with a typed, mutable syntax tree and a plugin API for defining custom syntax.

Try the [browser demo](https://gsgfs7.github.io/markdown-it-rs/) or read the [API documentation on docs.rs](https://docs.rs/markdown-it-rs).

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
cargo add markdown-it-rs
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

See the `examples/ferris` folder for a detailed guide to the markdown-it style low-level rule API (Core / Inline / Block).

## Performance

End-to-end Markdown-to-HTML throughput in MiB/s across 121 documents with raw HTML enabled.
Higher is better. Geomean values above 1× favor `markdown-it-rs`.

<!-- benchmark:start -->
| Engine                | README |  Docs | Articles | Multilingual |  Spec |   Geomean |
| --------------------- | -----: | ----: | -------: | -----------: | ----: | --------: |
| **markdown-it-rs**    |   80.1 | 120.3 |     84.0 |        241.0 | 140.2 | **1.00×** |
| pulldown-cmark (Rust) |  200.6 | 235.9 |    187.7 |        432.3 | 230.0 |     0.50× |
| md4c (C)              |  187.8 | 267.6 |    190.6 |        401.6 | 183.8 |     0.52× |
| cmark (C)             |  119.2 | 131.2 |    110.2 |        233.8 | 115.1 |     0.90× |
| comrak (Rust)         |  111.0 | 129.1 |    101.4 |        247.7 | 103.7 |     0.94× |
| Markdig (C#)          |  105.3 | 141.7 |     94.1 |        275.2 |  95.4 |     0.94× |
| goldmark (Go)         |   55.0 |  56.6 |     53.9 |         89.9 |  68.1 |     1.93× |
| Marked (JS)           |   21.3 |  30.2 |     20.2 |         47.9 |  29.8 |     4.30× |
| markdown-it (JS)      |   16.4 |  27.9 |     18.0 |         44.0 |  27.4 |     4.88× |
| markdown-rs (Rust)    |    7.5 |   8.1 |      7.4 |         10.8 |   3.8 |    17.17× |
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
- [syntect](https://github.com/trishume/syntect) — the syntax highlighting
  engine used by `plugins::extra::syntect`.
- [katex-rs](https://github.com/katex-rs/katex-rs) — a Rust KaTeX
  implementation used by `plugins::extra::math` with the `katex` feature.

## License

Licensed under [MIT](LICENSE). See [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES) for third-party notices.

This project is a fork of [markdown-it-rust/markdown-it](https://github.com/markdown-it-rust/markdown-it).
