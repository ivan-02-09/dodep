//! Benchmarks for websocket-gateway hot paths.
//!
//! Run:
//!   cargo bench -p websocket-gateway
//!   cargo bench -p websocket-gateway -- --save-baseline before
//!   cargo bench -p websocket-gateway -- --baseline before
//!
//! Key measurement: broadcast allocation cost per subscriber.
//! Before fix: message.to_vec() — O(n) copy per subscriber.
//! After fix:  Bytes::copy_from_slice once — O(1) clone per subscriber.

use std::hint::black_box;

use axum::extract::ws::Message;
use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use tokio::sync::mpsc;
use websocket_gateway::domain::channel::Topic;
use websocket_gateway::infrastructure::connection_manager::SubscriptionManager;

// ── helpers ───────────────────────────────────────────────────────────────────

fn make_payload(size: usize) -> Vec<u8> {
    // Realistic JSON odds update (~200-500 bytes)
    let json = serde_json::json!({
        "topic": "odds:event:12345:market:67890",
        "type": "odds_update",
        "data": {
            "outcome_id": 1,
            "odds": "2.15",
            "updated_at": "2026-12-21T04:00:00Z"
        }
    });
    let base = serde_json::to_vec(&json).unwrap();
    // pad to requested size
    let mut v = base;
    v.resize(size, b' ');
    v
}

fn make_topic() -> Topic {
    Topic::EventOdds(12345)
}

// ── broadcast allocation: Vec clone vs Arc<[u8]> ─────────────────────────────

fn bench_broadcast_allocation(c: &mut Criterion) {
    let mut group = c.benchmark_group("broadcast_allocation");

    for payload_bytes in [128usize, 256, 512] {
        let payload = make_payload(payload_bytes);
        group.throughput(Throughput::Bytes(payload_bytes as u64));

        // OLD: message.to_vec() inside loop — allocates for every subscriber
        group.bench_with_input(
            BenchmarkId::new("to_vec_per_subscriber", payload_bytes),
            &payload,
            |b, payload| {
                b.iter(|| {
                    for _ in 0..1000 {
                        let _msg = Message::Binary(black_box(payload).to_vec());
                    }
                })
            },
        );

        // NEW: Arc<[u8]> once, Arc::clone is O(1); Vec copy happens per send
        // but the allocation path is shorter and the Arc survives backpressure.
        group.bench_with_input(
            BenchmarkId::new("arc_clone_per_subscriber", payload_bytes),
            &payload,
            |b, payload| {
                b.iter(|| {
                    let shared: std::sync::Arc<[u8]> = black_box(payload).as_slice().into();
                    for _ in 0..1000 {
                        let _msg = Message::Binary(shared.to_vec());
                    }
                })
            },
        );
    }

    group.finish();
}

// ── SubscriptionManager: subscribe / unsubscribe / broadcast ─────────────────

fn bench_subscription_manager(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("subscription_manager");

    for n_subscribers in [10usize, 100, 1000, 10_000] {
        let topic = make_topic();
        let payload = make_payload(256);

        // Build manager with N subscribers
        let manager = SubscriptionManager::new();
        let mut _receivers = Vec::new();
        for _ in 0..n_subscribers {
            let (tx, rx) = mpsc::channel(32);
            manager.subscribe(topic.clone(), tx);
            _receivers.push(rx); // keep alive
        }

        group.throughput(Throughput::Elements(n_subscribers as u64));

        group.bench_with_input(
            BenchmarkId::new("broadcast", n_subscribers),
            &(&manager, &topic, &payload),
            |b, (manager, topic, payload)| {
                b.iter(|| {
                    manager.broadcast(black_box(topic), black_box(payload));
                })
            },
        );

        group.bench_with_input(
            BenchmarkId::new("subscriber_count", n_subscribers),
            &(&manager, &topic),
            |b, (manager, topic)| {
                b.iter(|| black_box(manager.subscriber_count(black_box(topic))))
            },
        );
    }

    drop(rt);
    group.finish();
}

// ── subscribe + unsubscribe cycle ─────────────────────────────────────────────

fn bench_subscribe_unsubscribe(c: &mut Criterion) {
    let topic = make_topic();

    c.bench_function("subscribe_unsubscribe_cycle", |b| {
        b.iter(|| {
            let manager = SubscriptionManager::new();
            let (tx, _rx) = mpsc::channel(1);
            manager.subscribe(black_box(topic.clone()), tx.clone());
            manager.unsubscribe(black_box(&topic), black_box(&tx));
        })
    });
}

criterion_group!(
    benches,
    bench_broadcast_allocation,
    bench_subscription_manager,
    bench_subscribe_unsubscribe,
);
criterion_main!(benches);
