use std::hint::black_box;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use markdown_it_rs_smallstr::{INLINE_CAP, SmallStr};

fn bench_from_str(c: &mut Criterion) {
    let inputs: &[(&str, &str)] = &[
        ("1B", "*"),
        ("3B_utf8", "—"),
        ("12B", "hello world!"),
        ("23B_inline_max", "0123456789abcdefghijklm"),
        (
            "48B_heap",
            "A slightly longer Markdown text node on the heap",
        ),
        (
            "256B_heap",
            "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor..",
        ),
    ];

    debug_assert_eq!(inputs[3].1.len(), INLINE_CAP);

    let mut group = c.benchmark_group("smallstr/from_str");
    for &(label, input) in inputs {
        group.throughput(Throughput::Bytes(input.len() as u64));
        group.bench_with_input(BenchmarkId::new("SmallStr", label), input, |b, s| {
            b.iter(|| black_box(SmallStr::from_str_slice(black_box(s))))
        });
        group.bench_with_input(BenchmarkId::new("String", label), input, |b, s| {
            b.iter(|| black_box(String::from(black_box(s))))
        });
    }
    group.finish();
}

fn bench_as_str_batch(c: &mut Criterion) {
    let inline_small: Vec<SmallStr> = (0..256)
        .map(|i| SmallStr::from_str_slice(&format!("tok_{i}")))
        .collect();
    let inline_string: Vec<String> = (0..256).map(|i| format!("tok_{i}")).collect();

    let heap_small: Vec<SmallStr> = (0..256)
        .map(|i| SmallStr::from_str_slice(&format!("a longer heap-backed markdown paragraph {i}")))
        .collect();
    let heap_string: Vec<String> = (0..256)
        .map(|i| format!("a longer heap-backed markdown paragraph {i}"))
        .collect();

    let mixed_small: Vec<SmallStr> = (0..256)
        .map(|i| {
            if i % 4 == 0 {
                SmallStr::from_str_slice(&format!("a longer heap-backed markdown paragraph {i}"))
            } else {
                SmallStr::from_str_slice(&format!("tok_{i}"))
            }
        })
        .collect();
    let mixed_string: Vec<String> = mixed_small.iter().map(|s| s.as_str().to_owned()).collect();

    let mut group = c.benchmark_group("smallstr/as_str_256");
    group.throughput(Throughput::Elements(256));

    for (label, smalls, strings) in [
        ("inline", &inline_small, &inline_string),
        ("heap", &heap_small, &heap_string),
        ("mixed_75_inline", &mixed_small, &mixed_string),
    ] {
        group.bench_function(BenchmarkId::new("SmallStr", label), |b| {
            b.iter(|| {
                let mut sum = 0usize;
                for s in black_box(smalls) {
                    let bytes = s.as_str().as_bytes();
                    sum = sum.wrapping_add(bytes.len() + bytes[0] as usize);
                }
                black_box(sum)
            })
        });
        group.bench_function(BenchmarkId::new("String", label), |b| {
            b.iter(|| {
                let mut sum = 0usize;
                for s in black_box(strings) {
                    let bytes = s.as_str().as_bytes();
                    sum = sum.wrapping_add(bytes.len() + bytes[0] as usize);
                }
                black_box(sum)
            })
        });
    }
    group.finish();
}

fn bench_push_str(c: &mut Criterion) {
    let mut group = c.benchmark_group("smallstr/push_str");

    group.bench_function("SmallStr/inline_3x6B", |b| {
        b.iter(|| {
            let mut s = SmallStr::new();
            s.push_str(black_box("hello "));
            s.push_str(black_box("world "));
            s.push_str(black_box("rust!!"));
            black_box(s)
        })
    });
    group.bench_function("String/inline_3x6B", |b| {
        b.iter(|| {
            let mut s = String::new();
            s.push_str(black_box("hello "));
            s.push_str(black_box("world "));
            s.push_str(black_box("rust!!"));
            black_box(s)
        })
    });

    group.bench_function("SmallStr/promote_to_heap", |b| {
        b.iter(|| {
            let mut s = SmallStr::from_str_slice(black_box("prefix text "));
            s.push_str(black_box("exceeding inline capacity on append"));
            black_box(s)
        })
    });
    group.bench_function("String/promote_to_heap", |b| {
        b.iter(|| {
            let mut s = String::from(black_box("prefix text "));
            s.push_str(black_box("exceeding inline capacity on append"));
            black_box(s)
        })
    });

    group.finish();
}

fn bench_replace_range(c: &mut Criterion) {
    let mut group = c.benchmark_group("smallstr/replace_range");

    // Smartquotes-style replacement: ASCII `"` -> UTF-8 `“` (1B -> 3B) within inline buffer.
    group.bench_function("SmallStr/inline_smartquote", |b| {
        b.iter_batched(
            || SmallStr::from_str_slice("\"hello\""),
            |mut s| {
                s.replace_range(0..1, "\u{201c}");
                s.replace_range(s.len() - 1..s.len(), "\u{201d}");
                black_box(s)
            },
            BatchSize::SmallInput,
        )
    });
    group.bench_function("String/inline_smartquote", |b| {
        b.iter_batched(
            || String::from("\"hello\""),
            |mut s| {
                s.replace_range(0..1, "\u{201c}");
                s.replace_range(s.len() - 1..s.len(), "\u{201d}");
                black_box(s)
            },
            BatchSize::SmallInput,
        )
    });

    // Heap-backed replacement.
    let long = "\"a longer sentence that definitely lives on the heap\"";
    group.bench_function("SmallStr/heap_smartquote", |b| {
        b.iter_batched(
            || SmallStr::from_str_slice(long),
            |mut s| {
                s.replace_range(0..1, "\u{201c}");
                s.replace_range(s.len() - 1..s.len(), "\u{201d}");
                black_box(s)
            },
            BatchSize::SmallInput,
        )
    });
    group.bench_function("String/heap_smartquote", |b| {
        b.iter_batched(
            || String::from(long),
            |mut s| {
                s.replace_range(0..1, "\u{201c}");
                s.replace_range(s.len() - 1..s.len(), "\u{201d}");
                black_box(s)
            },
            BatchSize::SmallInput,
        )
    });

    group.finish();
}

fn bench_batch_build_drop(c: &mut Criterion) {
    let short_inputs: Vec<&str> = (0..256)
        .map(|i| match i % 5 {
            0 => " ",
            1 => "the",
            2 => "markdown",
            3 => "hello world!",
            _ => "0123456789abcdefghijklm",
        })
        .collect();

    let mut group = c.benchmark_group("smallstr/batch_256_short_build_drop");
    group.throughput(Throughput::Elements(256));
    group.bench_function("SmallStr", |b| {
        b.iter(|| {
            let mut out = Vec::with_capacity(256);
            for &s in black_box(&short_inputs) {
                out.push(SmallStr::from_str_slice(s));
            }
            black_box(out)
        })
    });
    group.bench_function("String", |b| {
        b.iter(|| {
            let mut out = Vec::with_capacity(256);
            for &s in black_box(&short_inputs) {
                out.push(String::from(s));
            }
            black_box(out)
        })
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_from_str,
    bench_batch_build_drop,
    bench_as_str_batch,
    bench_push_str,
    bench_replace_range,
);
criterion_main!(benches);
