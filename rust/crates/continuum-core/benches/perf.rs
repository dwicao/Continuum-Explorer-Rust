//! Wave-0 perf baselines (CI advisory job). Guards the documented wins:
//! cached-lowercase sort keys (no per-compare allocations) and the
//! allocation-light formatters delegating from Kotlin UI code.

use continuum_core::sort::{compare_names, sort_indices, SortColumn};
use continuum_core::{format_duration_ms, format_size_iec};
use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn fixture(n: usize) -> (Vec<String>, Vec<bool>, Vec<i64>, Vec<i64>) {
    let names: Vec<String> = (0..n)
        .map(|i| format!("File_{:05}.txt", (i * 7919) % n))
        .collect();
    let is_dir: Vec<bool> = (0..n).map(|i| i % 10 == 0).collect();
    let lengths: Vec<i64> = (0..n).map(|i| (i as i64 * 12345) % 1_000_000).collect();
    let modified: Vec<i64> = (0..n).map(|i| 1_700_000_000_000 + i as i64 * 60_000).collect();
    (names, is_dir, lengths, modified)
}

fn bench_sort(c: &mut Criterion) {
    let (names, is_dir, lengths, modified) = fixture(2000);
    c.bench_function("sort_indices/name/2000", |b| {
        b.iter(|| {
            sort_indices(
                black_box(&names),
                &is_dir,
                &lengths,
                &modified,
                SortColumn::Name,
                true,
            )
        })
    });
    c.bench_function("sort_indices/size/2000", |b| {
        b.iter(|| {
            sort_indices(
                black_box(&names),
                &is_dir,
                &lengths,
                &modified,
                SortColumn::Size,
                false,
            )
        })
    });
    c.bench_function("compare_names", |b| {
        b.iter(|| {
            compare_names(
                black_box("File_01024.txt"),
                black_box("file_1023.txt"),
            )
        })
    });
}

fn bench_format(c: &mut Criterion) {
    c.bench_function("format_size_iec", |b| {
        b.iter(|| format_size_iec(black_box(1_234_567_890)))
    });
    c.bench_function("format_duration_ms", |b| {
        b.iter(|| format_duration_ms(black_box(3_801_000)))
    });
}

criterion_group!(benches, bench_sort, bench_format);
criterion_main!(benches);
