//! The daemon's counters, for `shoji debug stats`: how much each pane moved and how long
//! input and output took to get through the daemon (the hop latency budget).
//!
//! Counters are atomics, updated where the work happens without locks or allocation,
//! and read whenever a client asks. A pane keeps its own (see [`Pane::stats`]); a
//! client's are [`ClientStats`], listed in [`Clients`] while it's connected.
//!
//! [`Pane::stats`]: crate::Pane::stats

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// How many sub-buckets each power of two is split into. A recorded duration is
/// reported as its bucket's upper end, at most an eighth above it.
const SUB_BUCKETS: u64 = 8;

/// The longest duration told apart from longer ones, in nanoseconds: about 68 seconds.
/// Longer ones are counted as this long, apart from the exact maximum.
const MAX_NANOS: u64 = (1 << 36) - 1;

/// Enough buckets for every duration up to [`MAX_NANOS`].
const BUCKETS: usize = bucket(MAX_NANOS) + 1;

/// A distribution of durations: record from any thread, summarize from any other.
///
/// Durations are counted in buckets that grow with the duration (eight to each power of
/// two of nanoseconds), so a percentile is found to within an eighth of its value in
/// fixed memory, about 2 KiB.
#[derive(Debug)]
pub(crate) struct Latencies {
    buckets: [AtomicU64; BUCKETS],
    max_nanos: AtomicU64,
}

impl Default for Latencies {
    fn default() -> Self {
        Self {
            buckets: std::array::from_fn(|_| AtomicU64::new(0)),
            max_nanos: AtomicU64::new(0),
        }
    }
}

impl Latencies {
    /// Counts one occurrence that took `duration`.
    pub(crate) fn record(&self, duration: Duration) {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        self.buckets[bucket(nanos.min(MAX_NANOS))].fetch_add(1, Ordering::Relaxed);
        self.max_nanos.fetch_max(nanos, Ordering::Relaxed);
    }

    /// The distribution so far. Durations recorded while it's being read may be left
    /// out.
    #[must_use]
    pub(crate) fn summary(&self) -> LatencySummary {
        let counts: [u64; BUCKETS] =
            std::array::from_fn(|index| self.buckets[index].load(Ordering::Relaxed));
        let count = counts.iter().sum();
        if count == 0 {
            return LatencySummary::default();
        }
        let max = Duration::from_nanos(self.max_nanos.load(Ordering::Relaxed));
        let percentile = |fraction: f64| {
            // The rank of the occurrence at `fraction` of the count, from 1.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss,
                reason = "a count of occurrences is far below 2^52, and the rank is in 1..=count"
            )]
            let rank = ((count as f64) * fraction).ceil().max(1.0) as u64;
            let mut seen = 0;
            for (index, &bucket_count) in counts.iter().enumerate() {
                seen += bucket_count;
                if seen >= rank {
                    return Duration::from_nanos(upper_end(index)).min(max);
                }
            }
            max
        };
        LatencySummary {
            count,
            p50: percentile(0.50),
            p99: percentile(0.99),
            max,
        }
    }
}

/// A summary of recorded durations: all zero when nothing was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LatencySummary {
    /// How many durations were recorded.
    pub count: u64,
    /// Half took at most this long.
    pub p50: Duration,
    /// 99 in 100 took at most this long.
    pub p99: Duration,
    /// The longest.
    pub max: Duration,
}

/// The bucket `nanos` is counted in. Below [`SUB_BUCKETS`] nanoseconds each value has
/// a bucket of its own; above, each power of two is split into [`SUB_BUCKETS`].
#[expect(
    clippy::cast_possible_truncation,
    reason = "every bucket index is below BUCKETS, a few hundred"
)]
const fn bucket(nanos: u64) -> usize {
    if nanos < SUB_BUCKETS {
        return nanos as usize;
    }
    let power = nanos.ilog2() as u64;
    let shift = power - SUB_BUCKETS.ilog2() as u64;
    let sub = (nanos >> shift) - SUB_BUCKETS;
    (SUB_BUCKETS + shift * SUB_BUCKETS + sub) as usize
}

/// The longest duration counted in bucket `index`, in nanoseconds.
fn upper_end(index: usize) -> u64 {
    let index = index as u64;
    if index < SUB_BUCKETS {
        return index;
    }
    let shift = (index - SUB_BUCKETS) / SUB_BUCKETS;
    let sub = (index - SUB_BUCKETS) % SUB_BUCKETS;
    ((SUB_BUCKETS + sub + 1) << shift) - 1
}

/// What one client has been sent since it connected.
#[derive(Debug)]
pub(crate) struct ClientStats {
    /// The connection's number, as the daemon's log shows it.
    pub(crate) connection: u64,
    /// The name the client gave in its hello, once it has.
    pub(crate) name: OnceLock<String>,
    /// Screen updates sent.
    pub(crate) screen_updates: AtomicU64,
    /// From reading a pane's output to writing the update that shows it.
    pub(crate) output_latency: Latencies,
}

impl ClientStats {
    pub(crate) fn new(connection: u64) -> Self {
        Self {
            connection,
            name: OnceLock::new(),
            screen_updates: AtomicU64::new(0),
            output_latency: Latencies::default(),
        }
    }
}

/// The connected clients' counters, by connection number.
#[derive(Debug, Default)]
pub(crate) struct Clients(Mutex<BTreeMap<u64, Arc<ClientStats>>>);

impl Clients {
    fn map(&self) -> MutexGuard<'_, BTreeMap<u64, Arc<ClientStats>>> {
        // Each update is one map operation, so a poisoned lock still guards a valid map.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Lists `stats` until the returned guard is dropped, when the client disconnects.
    pub(crate) fn register(self: &Arc<Self>, stats: Arc<ClientStats>) -> Registration {
        let connection = stats.connection;
        self.map().insert(connection, stats);
        Registration {
            clients: Arc::clone(self),
            connection,
        }
    }

    /// Every connected client's counters, in the order they connected.
    pub(crate) fn list(&self) -> Vec<Arc<ClientStats>> {
        self.map().values().cloned().collect()
    }
}

/// Keeps a client listed in [`Clients`] until dropped.
#[derive(Debug)]
pub(crate) struct Registration {
    clients: Arc<Clients>,
    connection: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.clients.map().remove(&self.connection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_recorded_is_all_zero() {
        assert_eq!(Latencies::default().summary(), LatencySummary::default());
    }

    #[test]
    fn every_bucket_starts_where_the_last_ended() {
        let mut expected = 0;
        for index in 0..BUCKETS {
            assert_eq!(bucket(expected), index, "the first value of bucket {index}");
            let end = upper_end(index);
            assert_eq!(bucket(end), index, "the last value of bucket {index}");
            expected = end + 1;
        }
        assert_eq!(upper_end(BUCKETS - 1), MAX_NANOS);
    }

    #[test]
    fn buckets_are_within_an_eighth_of_their_values() {
        for nanos in [8, 9, 100, 1_000, 35_000, 999_999, 1_000_000, MAX_NANOS] {
            let end = upper_end(bucket(nanos));
            assert!(end >= nanos, "{nanos} ns is in a bucket ending at {end}");
            assert!(end - nanos <= nanos / 8, "{nanos} ns reported as {end}");
        }
    }

    #[test]
    fn percentiles_and_the_maximum_come_from_what_was_recorded() {
        let latencies = Latencies::default();
        for micros in 1..=100 {
            latencies.record(Duration::from_micros(micros));
        }
        let summary = latencies.summary();
        assert_eq!(summary.count, 100);
        assert!(
            (50_000..=56_250).contains(&summary.p50.as_nanos()),
            "{summary:?}"
        );
        assert!(
            (99_000..=100_000).contains(&summary.p99.as_nanos()),
            "{summary:?}"
        );
        assert_eq!(summary.max, Duration::from_micros(100));
    }

    #[test]
    fn a_single_duration_is_every_percentile_and_never_overstated() {
        let latencies = Latencies::default();
        latencies.record(Duration::from_nanos(35_001));
        let exact = Duration::from_nanos(35_001);
        assert_eq!(
            latencies.summary(),
            LatencySummary {
                count: 1,
                p50: exact,
                p99: exact,
                max: exact,
            }
        );
    }

    #[test]
    fn durations_too_long_to_bucket_still_count_with_their_maximum() {
        let latencies = Latencies::default();
        latencies.record(Duration::from_secs(3_600));
        let summary = latencies.summary();
        assert_eq!(summary.count, 1);
        assert_eq!(summary.max, Duration::from_secs(3_600));
        assert_eq!(summary.p99, Duration::from_nanos(MAX_NANOS));
    }

    #[test]
    fn a_client_is_listed_until_its_registration_drops() {
        let clients = Arc::new(Clients::default());
        let first = clients.register(Arc::new(ClientStats::new(2)));
        let second = clients.register(Arc::new(ClientStats::new(1)));
        let listed = |clients: &Clients| -> Vec<u64> {
            clients
                .list()
                .iter()
                .map(|client| client.connection)
                .collect()
        };
        assert_eq!(listed(&clients), [1, 2]);
        drop(first);
        assert_eq!(listed(&clients), [1]);
        drop(second);
        assert!(clients.list().is_empty());
    }
}
