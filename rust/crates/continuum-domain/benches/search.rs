//! Wave-0 perf baseline: batch search filter (parse once, evaluate over
//! arrays) — the path SearchManager uses instead of per-file match calls.

use continuum_domain::search::filter_batch;
use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_filter_batch(c: &mut Criterion) {
    let n = 2000;
    let names: Vec<String> = (0..n)
        .map(|i| format!("photo_{:05}.jpg", (i * 104729) % n))
        .collect();
    let is_dirs: Vec<bool> = (0..n).map(|i| i % 20 == 0).collect();
    let mimes: Vec<Option<String>> = (0..n)
        .map(|i| {
            if i % 3 == 0 {
                Some("image/jpeg".to_string())
            } else {
                None
            }
        })
        .collect();
    c.bench_function("filter_batch/photo/2000", |b| {
        b.iter(|| {
            filter_batch(
                black_box(&names),
                &is_dirs,
                &mimes,
                black_box("photo AND NOT raw"),
            )
        })
    });
}

criterion_group!(benches, bench_filter_batch);
criterion_main!(benches);
