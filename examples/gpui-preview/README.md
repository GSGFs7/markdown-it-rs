# gpui-preview

Standalone GPUI split-editor and live Markdown preview example consuming `markdown_it::Document` directly (no HTML/WebView).

## Usage

```bash
# Run with repository README.md by default, or pass a file path / "-" for stdin
cargo run --manifest-path examples/gpui-preview/Cargo.toml
cargo run --manifest-path examples/gpui-preview/Cargo.toml -- path/to/file.md

# Headless Parse + Document -> IR benchmark
cargo run --manifest-path examples/gpui-preview/Cargo.toml -- --bench

# Unit tests
cargo test --manifest-path examples/gpui-preview/Cargo.toml
```
