# markdown-it-rs-smallstr

Internal, zero-dependency 2-state small string (`24 B` on 64-bit / `12 B` on 32-bit, inline up to `23` / `11` bytes, otherwise delegating to `String`) used by [`markdown-it-rs`](https://github.com/GSGFs7/markdown-it-rs) to keep the main crate `#![forbid(unsafe_code)]`.

This crate is maintained for internal use by `markdown-it-rs`; read `src/lib.rs` if you want the layout and safety details.

## Benchmarks

```sh
# in project root
cargo bench --manifest-path benchmarks/Cargo.toml --bench smallstr
```

| Benchmark | `SmallStr` | `String` | Ratio |
| --- | ---: | ---: | ---: |
| `batch_256_short_build_drop` | **1.68 µs** | 5.73 µs | **3.42×** |
| `push_str/inline_3x6B` | **15.5 ns** | 60.7 ns | **3.92×** |
| `push_str/promote_to_heap` | **29.0 ns** | 40.0 ns | **1.38×** |
| `replace_range/inline_smartquote` | **15.8 ns** | 29.6 ns | **1.87×** |
| `as_str_256/inline` | 128.2 ns | 125.9 ns | 0.98× |
| `as_str_256/mixed_75_inline` | 142.8 ns | 126.1 ns | 0.88× |
| `as_str_256/heap` | 188.1 ns | 126.1 ns | 0.67× |

## License

MIT
