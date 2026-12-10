use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::inline::{InlineRule, InlineState};

/// A marker rule that never matches, so a text run without `%` is scanned to
/// the end of the source by a single `TextScanner::find` call.
struct StopPercent;

impl InlineRule for StopPercent {
    const MARKER: char = '%';

    fn run(_: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        None
    }
}

fn parser() -> MarkdownIt {
    let mut md = MarkdownIt::empty();
    md.inline.add_rule::<StopPercent>();
    md
}

fn benchmark(c: &mut Criterion) {
    let md = parser();

    // One `find` call over a run of the given length, including the positions
    // around the inline/tail split.
    let mut group = c.benchmark_group("text_scanner/scan-to-end");
    for len in [8usize, 16, 24, 32, 33, 40, 48, 64, 128, 1024, 65536] {
        let source = "a".repeat(len);
        group.throughput(Throughput::Bytes(len as u64));
        group.bench_with_input(BenchmarkId::from_parameter(len), &source, |b, source| {
            b.iter(|| black_box(md.parse_inline(black_box(source))))
        });
    }
    group.finish();

    // Realistic shape: many short runs separated by a registered marker.
    let mut group = c.benchmark_group("text_scanner/short-runs");
    for run in [1usize, 4, 8, 16, 32] {
        let source = format!("{}%", "a".repeat(run)).repeat(256);
        group.throughput(Throughput::Bytes(source.len() as u64));
        group.bench_with_input(BenchmarkId::from_parameter(run), &source, |b, source| {
            b.iter(|| black_box(md.parse_inline(black_box(source))))
        });
    }
    group.finish();
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
