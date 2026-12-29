//! Benchmarks on the design system in `crates/test`, which is a real project rather than a synthetic one.
//! Run with `cargo bench -p tokenfoundry-core`; add a name to run one group, for example `-- analysis`.

use std::hint::black_box;
use std::path::Path;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use tokenfoundry_core::{
    analysis::Analysis,
    compilation::Compilation,
    resolver::{Input, MemorySources},
};

const RESOLVER: &str = "test.resolver.json";

fn fixture() -> (String, MemorySources) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../test");
    let read = |path: &str| {
        std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("reading {path}: {e}"))
    };

    let resolver = read(RESOLVER);
    let mut sources = MemorySources::new();
    for path in [
        "primitives/colors.tokens.json",
        "primitives/size.tokens.json",
        "theme/light.tokens.json",
        "theme/dark.tokens.json",
    ] {
        sources.insert(path, read(path));
    }
    (resolver, sources)
}

fn compile(c: &mut Criterion) {
    let (resolver, sources) = fixture();
    let input = Input::new();

    let mut group = c.benchmark_group("compile");
    group.bench_function("load_and_compile", |b| {
        b.iter(|| Compilation::new(RESOLVER, &resolver, &sources, black_box(&input)))
    });
    group.bench_function("resolve", |b| {
        // `resolve` is cached, so each run needs a fresh compilation.
        b.iter_batched(
            || Compilation::new(RESOLVER, &resolver, &sources, &input),
            |compilation| compilation.resolve().map(|r| r.iter().count()),
            BatchSize::SmallInput,
        )
    });
    group.finish();
}

fn analysis(c: &mut Criterion) {
    let (resolver, sources) = fixture();
    let analysis = Analysis::compile(RESOLVER, &resolver, &sources).expect("fixture compiles");
    let paths: Vec<Vec<String>> = analysis.varying().iter().map(|p| p.to_vec()).collect();

    let mut group = c.benchmark_group("analysis");
    group.bench_function("compile_all_selections", |b| {
        b.iter(|| Analysis::compile(RESOLVER, &resolver, &sources))
    });
    group.bench_function("common", |b| b.iter(|| analysis.common()));
    group.bench_function("varying", |b| b.iter(|| analysis.varying()));
    group.bench_function("difference", |b| b.iter(|| analysis.difference(0, 1)));
    group.bench_function("variation_of_every_varying_token", |b| {
        b.iter(|| paths.iter().map(|p| analysis.variation(p)).count())
    });
    group.finish();
}

criterion_group!(benches, compile, analysis);
criterion_main!(benches);
