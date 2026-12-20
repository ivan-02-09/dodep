# rust-performance.skill.md
# GAMBLING PLATFORM — RUST PERFORMANCE OPTIMIZATION
# Version: 1.1.0
# Loaded by: Rust Core Agent

# ============================================================
# SECTION 1: CONTEXT
# ============================================================

Rust services handle latency-sensitive and high-throughput platform paths. Use the service SLO and a realistic workload to set targets; do not treat generic figures as universal guarantees.

Set the metric before optimizing: p95/p99 latency, throughput, memory, allocation rate, or binary size. If no target or workload is known, propose a measurable one. Profile before changing code. For cold or I/O-bound paths, prefer clear idiomatic code and do not claim a performance improvement without measurements.

## Performance workflow

1. **Establish the workload.** Record representative input sizes, concurrency, and the target metric.
2. **Measure a baseline.** Use a release benchmark with realistic inputs and `std::hint::black_box`; repeat on the same machine. Treat changes within run-to-run noise as no improvement.
3. **Profile the bottleneck.** Use `cargo flamegraph`, `samply`, or `perf` for CPU; use DHAT or heaptrack for allocations. Name the measured top costs before changing code.
4. **Change one major cost at a time.** Start with algorithm and data structure, then allocation/copies, memory layout, I/O batching, parallelism, and finally compiler settings.
5. **Re-measure after every change.** Continue while the profile shows a meaningful bottleneck and stop when the target is met or the profile is flat.
6. **Preserve behavior.** Cover touched edge cases and confirm output and financial semantics remain unchanged.
7. **Report evidence.** State the baseline and result, benchmark/profile commands, workload, changes made, and anything left unmeasured. Do not call a change faster without a measurement.

Before adding a helper or type on a hot path, search the repository for an existing equivalent and reuse or generalize it. Avoid introducing near-duplicate implementations.

# ============================================================
# SECTION 2: ALLOCATION AWARENESS
# ============================================================

```rust
// ── Avoid unnecessary allocations in hot paths ──

// ❌ BAD: Allocates String every call
fn format_cache_key(event_id: i64, market_id: i64) -> String {
    format!("odds:{}:{}", event_id, market_id) // heap allocation
}

// ✅ GOOD: Use write! into pre-allocated buffer
fn format_cache_key(buf: &mut String, event_id: i64, market_id: i64) {
    buf.clear();
    write!(buf, "odds:{}:{}", event_id, market_id).unwrap();
}

// ✅ GOOD: Use SmallVec for small collections
use smallvec::SmallVec;
type Selections = SmallVec<[Selection; 4]>; // stack-allocated up to 4

// ── Prefer &str over String in function parameters ──

// ❌ BAD
fn get_by_email(email: String) -> ... // forces caller to allocate

// ✅ GOOD
fn get_by_email(email: &str) -> ...   // borrows, no allocation

// ── Use Cow for conditional ownership ──
use std::borrow::Cow;

fn normalize_email(email: &str) -> Cow<'_, str> {
    if email.contains(char::is_uppercase) {
        Cow::Owned(email.to_lowercase()) // allocates only when needed
    } else {
        Cow::Borrowed(email) // zero-cost
    }
}

// ── Object pooling for frequently allocated types ──
use crossbeam::queue::ArrayQueue;

static BUFFER_POOL: Lazy<ArrayQueue<Vec<u8>>> = Lazy::new(|| {
    let queue = ArrayQueue::new(256);
    for _ in 0..256 {
        queue.push(Vec::with_capacity(4096)).ok();
    }
    queue
});

fn get_buffer() -> Vec<u8> {
    BUFFER_POOL.pop().unwrap_or_else(|| Vec::with_capacity(4096))
}

fn return_buffer(mut buf: Vec<u8>) {
    buf.clear();
    let _ = BUFFER_POOL.push(buf); // silently drops if pool full
}
============================================================
SECTION 3: ZERO-COPY PATTERNS
============================================================
Rust

// ── Use bytes::Bytes for shared immutable buffers ──
use bytes::Bytes;

// WebSocket broadcast: serialize once, share with all subscribers
pub async fn broadcast(&self, topic: &Topic, data: &impl Serialize) {
    let bytes = Bytes::from(serde_json::to_vec(data).unwrap());
    // Bytes is reference-counted — cloning is O(1)
    for sender in self.get_subscribers(topic) {
        let _ = sender.try_send(Message::Binary(bytes.clone())); // no copy
    }
}

// ── Use rkyv for zero-copy deserialization (cache) ──
use rkyv::{Archive, Deserialize, Serialize};

#[derive(Archive, Deserialize, Serialize)]
pub struct CachedOdds {
    pub event_id: i64,
    pub odds: Vec<(i64, i64)>, // (outcome_id, odds_as_i64)
}

// Read from cache without deserialization
let bytes = cache.get_bytes("odds:123").await?;
let archived = rkyv::check_archived_root::<CachedOdds>(&bytes)?;
let odds = archived.odds[0]; // access directly from bytes, no copy

// ── Use str instead of String where lifetime allows ──

// In request processing (short-lived):
struct BetContext<'a> {
    currency: &'a str,  // borrowed from request, no allocation
    ip: &'a str,
}
============================================================
SECTION 4: CONCURRENCY PATTERNS
============================================================
Rust

// ── DashMap for concurrent read-heavy maps ──
use dashmap::DashMap;

// Subscription manager: millions of reads, few writes
let subscriptions: DashMap<Topic, Vec<Sender>> = DashMap::new();
// Sharded map with per-shard synchronization; benchmark against alternatives.

// ── Atomic counters for metrics ──
use std::sync::atomic::{AtomicU64, Ordering};

static BETS_PLACED: AtomicU64 = AtomicU64::new(0);

fn record_bet() {
    BETS_PLACED.fetch_add(1, Ordering::Relaxed); // no lock, no contention
}

// ── Read-write lock for config that rarely changes ──
use tokio::sync::RwLock;

let config: Arc<RwLock<OddsConfig>> = Arc::new(RwLock::new(load_config()));

// Hot path: read lock (concurrent, fast)
let cfg = config.read().await;

// Cold path: write lock (exclusive, rare)
let mut cfg = config.write().await;
*cfg = new_config;

// ── Connection pooling (reuse, don't create per request) ──
// SQLx pool, Redis pool, HTTP client — all in AppState
// NEVER create pool/client inside a handler or service method
============================================================
SECTION 5: DATABASE PERFORMANCE
============================================================
text

1. REVIEW indexes for hot WHERE/order patterns using query plans and production-like data.
   Add indexes when they improve measured queries; each index adds storage and write cost.

2. USE prepared statements (SQLx does this automatically with query!)

3. AVOID N+1 queries — use JOIN or IN clause
   ❌ for bet in bets { get_selections(bet.id) }  // N+1
   ✅ get_selections_for_bets(&bet_ids)            // 1 query

4. USE cursor pagination, not OFFSET for large tables
   ❌ OFFSET 100000 LIMIT 20  // scans 100K rows
   ✅ WHERE id > $cursor ORDER BY id LIMIT 20

5. BATCH inserts for bulk operations
   Use QueryBuilder::push_values() for multi-row INSERT

6. MINIMIZE transaction scope
   ❌ Begin tx → call external API → commit  // holds lock during API call
   ✅ Call external API → begin tx → write → commit

7. USE connection pool wisely
   Size pools from database limits and measured concurrency, not a fixed CPU multiplier.
   Monitor pool wait time and set alerts from the service SLO.
============================================================
SECTION 6: CACHE PERFORMANCE
============================================================
text

1. USE pipeline for multiple cache operations
   ❌ get(key1).await; get(key2).await; get(key3).await;  // 3 round trips
   ✅ pipeline { get(key1); get(key2); get(key3); }.exec() // 1 round trip

2. USE appropriate serialization
   JSON:     easy debug, ~500 bytes for odds
   Protobuf: smaller (~200 bytes), faster parse
   rkyv:     zero-copy read, fastest for hot path

3. SET correct TTL
   Live odds:    3-5 seconds (stale odds = wrong bets)
   Pre-match:    30 seconds
   User profile: 5 minutes
   Game catalog:  10 minutes

4. WARM cache on service startup
   Load frequently accessed data before accepting traffic

5. USE cache-aside pattern (not write-through for most cases)
   Read: cache miss → DB → set cache
   Write: update DB → invalidate cache (not update)
============================================================
SECTION 7: PROFILING TOOLS
============================================================
text

CONTINUOUS PROFILING (production):
  CPU + memory flame graphs where supported by the service's observability setup
  Measure profiler overhead in the target environment before enabling broadly

DEVELOPMENT PROFILING:
  cargo flamegraph — generate flame graph from binary
  tokio-console — inspect async tasks and resources
  DHAT (via dhat crate) — heap allocation profiling

BENCHMARKING:
  criterion — statistical micro-benchmarks
  k6 — HTTP/WebSocket load testing (system level)

METRICS TO WATCH:
  p99 latency per endpoint (VictoriaMetrics)
  Memory RSS over time (should be flat, not growing)
  DB query duration (pg_stat_statements)
  Cache hit rate against a workload-specific target
  GC pauses: N/A (Rust has no GC — this is the advantage)
  Allocation rate (Pyroscope memory profile)
============================================================
SECTION 8: RELEASE BUILD OPTIMIZATION
============================================================
toml

# Cargo.toml [profile.release]
[profile.release]
lto = "thin"         # project default; measure tradeoffs before changing
codegen-units = 1    # better optimization, slower compile
strip = "symbols"    # smaller binary
panic = "abort"      # smaller binary, no unwinding overhead
opt-level = 3        # maximum optimization

# Keep the project's thin LTO setting as the default. Try lto = "fat" only
# as a measured experiment when the build-time and binary-size tradeoff fits.

# For even smaller binary:
# opt-level = "z"    # optimize for size over speed
Dockerfile

# Multi-stage build with distroless
FROM rust:1.80-bookworm AS builder
# ... build ...

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=builder /app/target/release/service /app/service
# Final image: ~30MB instead of ~1GB
============================================================
SECTION 9: ANTI-PATTERNS
============================================================
text

❌ NEVER optimize without profiling first (measure, don't guess)
❌ NEVER clone() in hot paths without checking if borrow works
❌ NEVER require owned String when a borrowed &str is sufficient
❌ NEVER choose SmallVec or ArrayVec without a real small bound and a reason
❌ NEVER allocate inside a loop when buffer can be reused
❌ NEVER replace a Mutex with an atomic or concurrent map unless its semantics fit
❌ NEVER hold locks across .await points
❌ NEVER use OFFSET pagination for large tables
❌ NEVER skip connection pooling (pool in AppState, not per-request)
❌ NEVER ignore cache hit rate; compare it with the target for this workload
❌ NEVER use debug build for benchmarks (release only)
❌ NEVER block tokio runtime with CPU-heavy work (use spawn_blocking)

## Additional rules for measured hot paths

- Choose an algorithm and data structure for the expected input size first. Avoid repeated scans when an indexed lookup or one-pass algorithm fits.
- Prefer contiguous `Vec<T>` data for sequential access. Consider struct-of-arrays or boxing a rare large enum variant only when profiling identifies a cache or layout cost.
- Reuse buffers and pre-size collections when capacity is known or estimable. Do not allocate or collect an intermediate `Vec` inside a hot loop without evidence it is acceptable.
- Use borrowed inputs (`&str`, `&[T]`) where ownership is not required. Do not clone just to silence borrow-checker errors; reconsider the ownership boundary.
- Keep the default `HashMap` hasher for attacker-controlled keys. Consider a faster hasher only for trusted keys and after measuring it.
- Batch I/O and use buffered readers/writers where repeated small system calls show up in profiles.
- Use `rayon` or other parallelism only when the workload is CPU-bound and the cost of sharing/scheduling is lower than the work saved.
- Do not reach for `unsafe` or SIMD first. Require a benchmark showing the safe implementation is the bottleneck, keep a safe fallback, and document every unsafe invariant with `// SAFETY:`.
- For CPU-heavy work in async services, use `spawn_blocking` or a dedicated CPU pool. Do not hold locks across `.await` or I/O.

## Benchmark and lint checklist

- Benchmark in release mode with representative data and `black_box`; keep a baseline for comparison.
- Configure `[profile.bench] debug = 1` when profiler symbols are needed.
- Run `cargo clippy --all-targets -- -W clippy::perf -W clippy::redundant_clone -W clippy::needless_pass_by_value`; fix findings or explain a justified allow.
- Use `RUSTFLAGS="-C target-cpu=native"` only for binaries that run on matching build hardware; do not ship that setting to heterogeneous hosts.
- Try allocator changes, PGO, or BOLT only after code-level bottlenecks are addressed and benchmark each change.
