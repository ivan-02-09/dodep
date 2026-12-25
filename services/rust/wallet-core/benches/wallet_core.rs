//! Benchmarks for wallet-core hot paths.
//!
//! Run:
//!   cargo bench -p wallet-core
//!   cargo bench -p wallet-core -- --save-baseline before
//!   cargo bench -p wallet-core -- --baseline before
//!
//! These benches cover pure-Rust logic (no DB/Redis required).
//! Integration benchmarks with a real DB belong in a separate k6 suite.

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use rust_decimal::Decimal;
use uuid::Uuid;

// ── helpers ───────────────────────────────────────────────────────────────────

fn dec(s: &str) -> Decimal {
    Decimal::try_from(s).unwrap()
}

// ── balance arithmetic (called on every credit/debit) ────────────────────────

fn bench_balance_arithmetic(c: &mut Criterion) {
    let mut group = c.benchmark_group("balance_arithmetic");

    let available = dec("9999.50");
    let locked = dec("100.00");
    let bonus = dec("25.00");
    let amount = dec("150.75");

    group.bench_function("debit_available", |b| {
        b.iter(|| {
            let new_available = black_box(available) - black_box(amount);
            black_box(new_available)
        })
    });

    group.bench_function("credit_available", |b| {
        b.iter(|| {
            let new_available = black_box(available) + black_box(amount);
            black_box(new_available)
        })
    });

    group.bench_function("lock_funds", |b| {
        b.iter(|| {
            let new_available = black_box(available) - black_box(amount);
            let new_locked = black_box(locked) + black_box(amount);
            black_box((new_available, new_locked, bonus))
        })
    });

    group.bench_function("unlock_funds", |b| {
        b.iter(|| {
            let new_available = black_box(available) + black_box(locked);
            let new_locked = black_box(locked) - black_box(locked);
            black_box((new_available, new_locked))
        })
    });

    group.finish();
}

// ── balance check (hot path: every debit checks this) ────────────────────────

fn bench_balance_check(c: &mut Criterion) {
    let available = dec("500.00");

    let mut group = c.benchmark_group("balance_check");

    for amount_str in ["10.00", "499.99", "500.00", "500.01"] {
        let amount = dec(amount_str);
        group.bench_with_input(
            BenchmarkId::new("has_sufficient_balance", amount_str),
            &amount,
            |b, amount| b.iter(|| black_box(available) >= black_box(*amount)),
        );
    }

    group.finish();
}

// ── outbox event JSON serialisation ──────────────────────────────────────────

fn bench_outbox_event_serialise(c: &mut Criterion) {
    let user_id = Uuid::new_v4();
    let txn_id = Uuid::new_v4();
    let ref_id = Uuid::new_v4();
    let amount = dec("150.75");

    c.bench_function("outbox_event_to_vec", |b| {
        b.iter(|| {
            serde_json::to_vec(&serde_json::json!({
                "event": "wallet_credited",
                "transaction_id": black_box(txn_id).to_string(),
                "user_id": black_box(user_id).to_string(),
                "wallet_type": "real",
                "amount": black_box(amount).to_string(),
                "currency": "USD",
                "reference_id": black_box(ref_id).to_string(),
                "reference_type": "deposit",
            }))
            .unwrap()
        })
    });
}

// ── cursor pagination vs OFFSET ───────────────────────────────────────────────
//
// No DB needed: we benchmark the *query string construction* cost and the
// branching logic to show the cursor path adds zero overhead versus building
// an OFFSET query.

fn bench_pagination_query_build(c: &mut Criterion) {
    let user_id = Uuid::new_v4();
    let cursor_id = Uuid::new_v4();
    let limit: i64 = 20;

    let mut group = c.benchmark_group("pagination_query_build");
    group.throughput(Throughput::Elements(1));

    // OLD: OFFSET path
    group.bench_function("offset_query", |b| {
        b.iter(|| {
            let _q = format!(
                "SELECT * FROM transactions WHERE user_id = '{}' ORDER BY created_at DESC LIMIT {} OFFSET {}",
                black_box(user_id),
                black_box(limit),
                black_box(100_000i64),
            );
        })
    });

    // NEW: cursor path (no OFFSET, O(log n) index seek in Postgres)
    group.bench_function("cursor_query", |b| {
        b.iter(|| {
            let _q = format!(
                "SELECT * FROM transactions WHERE user_id = '{}' AND id < '{}' ORDER BY id DESC LIMIT {}",
                black_box(user_id),
                black_box(cursor_id),
                black_box(limit),
            );
        })
    });

    group.finish();
}

// ── Uuid generation (new transaction / idempotency key) ──────────────────────

fn bench_uuid_v4(c: &mut Criterion) {
    c.bench_function("uuid_v4_new", |b| b.iter(|| black_box(Uuid::new_v4())));
}

criterion_group!(
    benches,
    bench_balance_arithmetic,
    bench_balance_check,
    bench_outbox_event_serialise,
    bench_pagination_query_build,
    bench_uuid_v4,
);
criterion_main!(benches);
