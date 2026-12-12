# Benchmarks

End-to-end Markdown-to-HTML comparison for the [performance table](../README.md#performance), plus a Criterion suite for parser internals.

## Quick start

```sh
python3 benchmarks/scripts/compare.py                          # full 10-engine run
python3 benchmarks/scripts/compare.py --quick                  # smoke test (3 samples)
python3 benchmarks/scripts/compare.py --language rust          # Rust engines only
python3 benchmarks/scripts/compare.py --engines markdown-it-rs,comrak
python3 benchmarks/scripts/report.py --update-readme           # refresh root README table
```

- **Requirements**: Python 3.10+ and `curl`. Full runs also need Rust (edition 2024), a C compiler + `pkg-config` (`md4c`, `md4c-html`, `libcmark`), Go 1.25+, Node.js 20.19+ (`npm`), and .NET 10 SDK. Filtered runs only build selected languages.
- **Options & output**: Use `--cpu N` on Linux to pin a logical CPU. Results are saved to `benchmarks/target/cross/` (`results.json`, `filtered.json`, or `quick.json`).

## Corpus (121 documents)

| Group        | Files |     KiB | Source                                                                                      |
| ------------ | ----: | ------: | ------------------------------------------------------------------------------------------- |
| README       |    30 |   211.2 | Open-source project READMEs across multiple languages                                       |
| Docs         |    30 |   442.9 | [The Rust Programming Language](https://github.com/rust-lang/book) chapters                 |
| Articles     |    30 |   224.0 | [Rust blog](https://github.com/rust-lang/blog.rust-lang.org) posts                          |
| Multilingual |    30 |   633.8 | [Open Source Guides](https://github.com/github/opensource.guide) (10 each: zh-hans, ja, ko) |
| Spec         |     1 |   200.2 | [CommonMark 0.31.2](../tests/fixtures/commonmark/spec.txt)                                  |
| **Total**    |   121 | 1,712.1 |                                                                                             |

External files are pinned by commit and SHA-256 in [corpus/manifest.json](corpus/manifest.json) and verified on every run (`download.py` can prefetch them). Files are rendered as-is (including front matter); the corpus favors technical writing and does not model chat or plugin-heavy sites.

The Spec group contains a single file, but it is a ~200 KiB document—comparable in total bytes to each of the 30-file groups—so the equal-weight geomean is not skewed toward a tiny input.

## Methodology

- **Isolation & warm-up**: Each engine/group runs in a fresh process with rotated order. Warm-up is ≥2s (Rust/C/Go), ≥3s (Node.js), or ≥6s (.NET).
- **Timing**: 30 samples per group; each sample runs full passes for ≥30 ms and divides elapsed time by pass count. File I/O, startup, and parser init are excluded.
- **Metrics**: Throughput is `input_bytes / median_pass_time` (MiB/s). Geomean is the equally weighted geometric mean of baseline-to-engine ratios across the 5 groups. Runs with >10% first-half vs. second-half drift or >5% CV are flagged.
- **Sanity check**: Each engine renders every document twice before timing to reject empty or unstable output, and counts normalized HTML differences against the baseline.

## Engines

All engines run in CommonMark mode with raw HTML enabled:

| Engine                   | Lang | Configuration                                    |
| ------------------------ | ---- | ------------------------------------------------ |
| markdown-it-rs pre-1.0.0 | Rust | `MarkdownIt::empty()` + `cmark` + `html`         |
| pulldown-cmark 0.13.6    | Rust | `Parser::new` + `html::push_html`                |
| comrak 1.4.0             | Rust | default + `render.r#unsafe = true`               |
| markdown-rs 1.0.0        | Rust | default + `compile.allow_dangerous_html = true`  |
| md4c 0.6.0               | C    | `md_html` with `MD_DIALECT_COMMONMARK`           |
| cmark 0.31.2             | C    | `cmark_markdown_to_html` with `CMARK_OPT_UNSAFE` |
| goldmark 1.8.7           | Go   | default + `html.WithUnsafe()`                    |
| Markdig 1.6.0            | C#   | `Markdown.ToHtml` with default pipeline          |
| markdown-it 15.0.3       | JS   | `new MarkdownIt("commonmark")`                   |
| Marked 18.0.5            | JS   | `new Marked({ gfm: false })`                     |

## Criterion

```sh
cargo bench --manifest-path benchmarks/Cargo.toml --bench throughput
```
