//! Pure-logic benchmarks: no rdkafka, no DB, no CMake needed.
//! Covers: odds calculation, Decimal constants, broadcast allocation,
//! balance arithmetic, outbox serialisation, cursor vs OFFSET query.
//!
//! Run:
//!   cargo bench -p bench-pure
//!   cargo bench -p bench-pure -- --save-baseline before
//!   cargo bench -p bench-pure -- --baseline before

use std::hint::black_box;
use std::sync::Arc;
use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use rust_decimal::Decimal;

fn dec(s: &str) -> Decimal { Decimal::try_from(s).unwrap() }

// ── ODDS CALCULATION (betting-engine) ────────────────────────────────────────

fn combined_odds_accumulator(selections: &[(Decimal,)]) -> Decimal {
    selections.iter().fold(Decimal::ONE, |acc, s| acc * s.0)
}

fn combined_odds_system(selections: &[(Decimal,)]) -> Decimal {
    let sum: Decimal = selections.iter().map(|s| s.0).sum();
    sum / Decimal::from(selections.len())
}

fn bench_combined_odds(c: &mut Criterion) {
    let mut group = c.benchmark_group("odds/combined");
    for n in [1usize, 4, 8, 16, 20] {
        let sels: Vec<(Decimal,)> = (0..n).map(|_| (dec("2.10"),)).collect();
        group.throughput(Throughput::Elements(n as u64));
        group.bench_with_input(BenchmarkId::new("accumulator", n), &sels, |b, s| {
            b.iter(|| combined_odds_accumulator(black_box(s)))
        });
        group.bench_with_input(BenchmarkId::new("system", n), &sels, |b, s| {
            b.iter(|| combined_odds_system(black_box(s)))
        });
    }
    group.finish();
}

// ── DECIMAL CONSTANTS: parse-every-call vs LazyLock ──────────────────────────

fn bench_decimal_constants(c: &mut Criterion) {
    let mut group = c.benchmark_group("decimal_constants");

    group.bench_function("parse_every_call", |b| {
        b.iter(|| {
            let min   = dec(black_box("0.10"));
            let max   = dec(black_box("10000.00"));
            let payout = dec(black_box("100000.00"));
            black_box((min, max, payout))
        })
    });

    static MIN:    std::sync::LazyLock<Decimal> = std::sync::LazyLock::new(|| dec("0.10"));
    static MAX:    std::sync::LazyLock<Decimal> = std::sync::LazyLock::new(|| dec("10000.00"));
    static PAYOUT: std::sync::LazyLock<Decimal> = std::sync::LazyLock::new(|| dec("100000.00"));

    group.bench_function("lazylock_deref", |b| {
        b.iter(|| black_box((*MIN, *MAX, *PAYOUT)))
    });

    group.finish();
}

// ── BROADCAST ALLOCATION: to_vec per subscriber vs Arc<[u8]> ─────────────────

fn bench_broadcast_allocation(c: &mut Criterion) {
    let mut group = c.benchmark_group("broadcast/allocation");
    for size in [128usize, 256, 512] {
        let payload = vec![0u8; size];
        group.throughput(Throughput::Bytes(size as u64));

        group.bench_with_input(BenchmarkId::new("to_vec_1000x", size), &payload, |b, p| {
            b.iter(|| {
                for _ in 0..1000 { let _ = black_box(p).to_vec(); }
            })
        });

        group.bench_with_input(BenchmarkId::new("arc_clone_1000x", size), &payload, |b, p| {
            b.iter(|| {
                let shared: Arc<[u8]> = black_box(p).as_slice().into();
                for _ in 0..1000 { let _ = black_box(shared.clone()); }
            })
        });
    }
    group.finish();
}

// ── BALANCE ARITHMETIC (wallet-core) ─────────────────────────────────────────

fn bench_balance_arithmetic(c: &mut Criterion) {
    let mut group = c.benchmark_group("balance/arithmetic");
    let available = dec("9999.50");
    let locked    = dec("100.00");
    let bonus     = dec("25.00");
    let amount    = dec("150.75");

    group.bench_function("debit",  |b| b.iter(|| black_box(available) - black_box(amount)));
    group.bench_function("credit", |b| b.iter(|| black_box(available) + black_box(amount)));
    group.bench_function("lock",   |b| b.iter(|| {
        let na = black_box(available) - black_box(amount);
        let nl = black_box(locked) + black_box(amount);
        black_box((na, nl, bonus))
    }));
    group.bench_function("check_sufficient", |b| {
        b.iter(|| black_box(available) >= black_box(amount))
    });
    group.finish();
}

// ── OUTBOX SERIALISATION ──────────────────────────────────────────────────────

fn bench_outbox_serialise(c: &mut Criterion) {
    let txn_id = "550e8400-e29b-41d4-a716-446655440000";
    let user_id = "550e8400-e29b-41d4-a716-446655440001";
    let amount = dec("150.75");

    c.bench_function("outbox/to_vec", |b| {
        b.iter(|| {
            serde_json::to_vec(&serde_json::json!({
                "event": "wallet_credited",
                "transaction_id": black_box(txn_id),
                "user_id": black_box(user_id),
                "wallet_type": "real",
                "amount": black_box(amount).to_string(),
                "currency": "USD",
            })).unwrap()
        })
    });
}

// ── CURSOR vs OFFSET QUERY BUILD ──────────────────────────────────────────────

fn bench_pagination(c: &mut Criterion) {
    let user_id = "550e8400-e29b-41d4-a716-446655440000";
    let cursor  = "550e8400-e29b-41d4-a716-446655440001";

    let mut group = c.benchmark_group("pagination/query_build");
    group.bench_function("offset_100k", |b| {
        b.iter(|| format!(
            "SELECT * FROM transactions WHERE user_id='{}' ORDER BY created_at DESC LIMIT 20 OFFSET {}",
            black_box(user_id), black_box(100_000i64)
        ))
    });
    group.bench_function("cursor", |b| {
        b.iter(|| format!(
            "SELECT * FROM transactions WHERE user_id='{}' AND id<'{}' ORDER BY id DESC LIMIT 20",
            black_box(user_id), black_box(cursor)
        ))
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_combined_odds,
    bench_decimal_constants,
    bench_broadcast_allocation,
    bench_balance_arithmetic,
    bench_outbox_serialise,
    bench_pagination,
);
criterion_main!(benches);
