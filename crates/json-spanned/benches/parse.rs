//! Parse time against input size. Throughput should stay flat as the size grows; a falling throughput means
//! something has gone super-linear, as the `IterInput` clone once did.

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use json_spanned::parse_json;

fn tokens_document(tokens: usize) -> String {
    let members = (0..tokens)
        .map(|i| {
            format!(
                r#""t{i}": {{"$type": "color", "$value": {{"colorSpace": "srgb", "components": [0.1, 0.2, 0.3]}}, "$description": "token number {i}"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!("{{\n{members}\n}}")
}

fn parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("parse_json");
    for tokens in [50, 200, 800, 3200] {
        let input = tokens_document(tokens);
        group.throughput(Throughput::Bytes(input.len() as u64));
        group.bench_with_input(BenchmarkId::from_parameter(tokens), &input, |b, input| {
            b.iter(|| parse_json(std::hint::black_box(input)))
        });
    }
    group.finish();
}

criterion_group!(benches, parse);
criterion_main!(benches);
