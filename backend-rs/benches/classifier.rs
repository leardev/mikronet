use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use mikrotik_network::services::classifier::Classifier;
use mikrotik_network::services::classifier::EMBEDDED_SIGNATURES;

fn bench(c: &mut Criterion) {
    let cls = Classifier::from_json(EMBEDDED_SIGNATURES).unwrap();
    c.bench_function("classify_uncached", |b| {
        let mut i = 0u32;
        b.iter(|| {
            i = i.wrapping_add(1);
            // A fresh classifier-equivalent miss: vary the hostname so the cache never hits
            let host = format!("edge-{i}.audio-ak-spotify-com.akamaized.net");
            black_box(cls.explain("TCP", Some(443), Some("AKAMAI-AS"), Some("akamai.com"), Some(&host), 1, false, None));
        })
    });
    c.bench_function("classify_cached", |b| {
        b.iter(|| black_box(cls.classify("TCP", Some(5223), Some("APPLE-ENGINEERING"), Some("apple.com"), None, false, None)))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
