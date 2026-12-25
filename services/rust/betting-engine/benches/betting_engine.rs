//! Benchmarks for betting-engine hot paths.
//!
//! Run:
//!   cargo bench -p betting-engine
//!   cargo bench -p betting-engine -- --save-baseline before   # save baseline
//!   cargo bench -p betting-engine -- --baseline before        # compare
//!
//! Profile (requires cargo-flamegraph):
//!   cargo flamegraph --bench betting_engine -p betting-engine -- --bench
//!
//! All inputs go through std::hint::black_box to prevent the compiler from
//! optimizing the measured work away.

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use rust_decimal::Decimal;
use uuid::Uuid;

use betting_engine::domain::bet::{BetType, SelectionRequest};
use betting_engine::domain::odds::{
    calculate_cashout_value, calculate_combined_odds, calculate_potential_win,
};

// ── helpers ──────────────────────────────────────────────────────────────────

fn make_selections(n: usize) -> Vec<SelectionRequest> {
    (0..n)
        .map(|i| SelectionRequest {
            event_id: i as i64 + 1,
            market_id: 1,
            outcome_id: 1,
            odds: Decimal::try_from("2.10").unwrap(),
        })
        .collect()
}

// ── odds calculation ─────────────────────────────────────────────────────────

fn bench_combined_odds(c: &mut Criterion) {
    let mut group = c.benchmark_group("combined_odds");

    for n in [1usize, 4, 8, 16, 20] {
        let sels = make_selections(n);
        group.throughput(Throughput::Elements(n as u64));

        group.bench_with_input(BenchmarkId::new("accumulator", n), &sels, |b, sels| {
            b.iter(|| calculate_combined_odds(black_box(sels), black_box(BetType::Accumulator)))
        });

        group.bench_with_input(BenchmarkId::new("system", n), &sels, |b, sels| {
            b.iter(|| calculate_combined_odds(black_box(sels), black_box(BetType::System)))
        });
    }

    group.finish();
}

fn bench_potential_win(c: &mut Criterion) {
    let stake = Decimal::try_from("150.00").unwrap();
    let odds = Decimal::try_from("3.75").unwrap();

    c.bench_function("potential_win", |b| {
        b.iter(|| calculate_potential_win(black_box(stake), black_box(odds)))
    });
}

fn bench_cashout_value(c: &mut Criterion) {
    let current = Decimal::try_from("2.10").unwrap();
    let original = Decimal::try_from("3.00").unwrap();
    let stake = Decimal::try_from("100.00").unwrap();
    let margin = Decimal::try_from("0.05").unwrap();

    c.bench_function("cashout_value", |b| {
        b.iter(|| {
            calculate_cashout_value(
                black_box(current),
                black_box(original),
                black_box(stake),
                black_box(margin),
            )
        })
    });
}

// ── BetResponse serialisation ─────────────────────────────────────────────────

fn bench_bet_response_serialise(c: &mut Criterion) {
    use betting_engine::domain::bet::{Bet, BetId, BetResponse, BetStatus, EventId, UserId};
    use betting_engine::domain::selection::Selection;
    use chrono::Utc;

    let bet = Bet {
        id: BetId(1),
        user_id: UserId(42),
        bet_type: BetType::Accumulator,
        status: BetStatus::Active,
        stake: Decimal::try_from("50.00").unwrap(),
        combined_odds: Decimal::try_from("8.40").unwrap(),
        potential_win: Decimal::try_from("420.00").unwrap(),
        actual_win: Decimal::ZERO,
        currency_code: "USD".into(),
        sport_id: Some(1),
        event_id: Some(EventId(100)),
        idempotency_key: Uuid::new_v4(),
        ip_address: None,
        device_fingerprint: None,
        placed_at: Utc::now(),
        settled_at: None,
        selections: (0..4)
            .map(|i| Selection {
                id: Some(i),
                bet_id: BetId(1),
                event_id: EventId(i),
                market_id: betting_engine::domain::bet::MarketId(1),
                outcome_id: betting_engine::domain::bet::OutcomeId(1),
                odds: Decimal::try_from("2.10").unwrap(),
                event_name: None,
                market_name: None,
                result: None,
                created_at: None,
                settled_at: None,
            })
            .collect(),
    };

    c.bench_function("bet_response_to_json", |b| {
        b.iter(|| {
            let resp = BetResponse::from(black_box(bet.clone()));
            serde_json::to_string(black_box(&resp)).unwrap()
        })
    });
}

// ── validate_stake (LazyLock vs inline parse) ─────────────────────────────────

fn bench_decimal_parse_vs_lazylock(c: &mut Criterion) {
    let mut group = c.benchmark_group("decimal_constants");

    // Simulates the OLD approach: parse from &str on every call
    group.bench_function("parse_every_call", |b| {
        b.iter(|| {
            let min = Decimal::try_from(black_box("0.10")).unwrap();
            let max = Decimal::try_from(black_box("10000.00")).unwrap();
            let payout = Decimal::try_from(black_box("100000.00")).unwrap();
            black_box((min, max, payout))
        })
    });

    // Simulates the NEW approach: LazyLock (already in memory)
    static MIN: std::sync::LazyLock<Decimal> =
        std::sync::LazyLock::new(|| Decimal::try_from("0.10").unwrap());
    static MAX: std::sync::LazyLock<Decimal> =
        std::sync::LazyLock::new(|| Decimal::try_from("10000.00").unwrap());
    static PAYOUT: std::sync::LazyLock<Decimal> =
        std::sync::LazyLock::new(|| Decimal::try_from("100000.00").unwrap());

    group.bench_function("lazylock_deref", |b| {
        b.iter(|| black_box((*MIN, *MAX, *PAYOUT)))
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_combined_odds,
    bench_potential_win,
    bench_cashout_value,
    bench_bet_response_serialise,
    bench_decimal_parse_vs_lazylock,
);
criterion_main!(benches);
