//! CPU math and the rolling per-container history that feeds the sparklines.

use std::collections::VecDeque;

use crate::model::StatsSample;

/// Number of points kept per series (about two minutes at one sample per second).
pub const HISTORY_LEN: usize = 120;

/// Docker CLI's formula: container CPU time delta over system CPU time delta, scaled by the
/// number of CPUs, so 100.0 means one fully used core.
pub fn cpu_percent(
    cpu_total: u64,
    pre_cpu_total: u64,
    system: u64,
    pre_system: u64,
    online_cpus: u32,
) -> f64 {
    let cpu_delta = cpu_total.saturating_sub(pre_cpu_total) as f64;
    let sys_delta = system.saturating_sub(pre_system) as f64;
    if cpu_delta <= 0.0 || sys_delta <= 0.0 {
        return 0.0;
    }
    cpu_delta / sys_delta * online_cpus.max(1) as f64 * 100.0
}

/// A fixed-size rolling series.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub points: VecDeque<f32>,
}

impl Series {
    pub fn push(&mut self, v: f32) {
        if self.points.len() >= HISTORY_LEN {
            self.points.pop_front();
        }
        self.points.push_back(v);
    }

    pub fn max(&self) -> f32 {
        self.points.iter().copied().fold(0.0, f32::max)
    }

    pub fn last(&self) -> f32 {
        self.points.back().copied().unwrap_or(0.0)
    }
}

/// Everything shown about one container's resource use.
#[derive(Clone, Debug, Default)]
pub struct StatsHistory {
    pub last: Option<StatsSample>,
    pub cpu: Series,
    pub mem: Series,
    /// Bytes per second.
    pub net_rx_rate: Series,
    pub net_tx_rate: Series,
    prev_net: Option<(u64, u64, f64)>,
}

impl StatsHistory {
    /// `at` is any monotonically increasing time in seconds (the sample's arrival time).
    pub fn push(&mut self, s: StatsSample, at: f64) {
        self.cpu.push(s.cpu_percent as f32);
        self.mem.push(s.mem_usage as f32);
        if let Some((rx, tx, t)) = self.prev_net {
            let dt = (at - t).max(0.001);
            self.net_rx_rate
                .push((s.net_rx.saturating_sub(rx)) as f32 / dt as f32);
            self.net_tx_rate
                .push((s.net_tx.saturating_sub(tx)) as f32 / dt as f32);
        } else {
            self.net_rx_rate.push(0.0);
            self.net_tx_rate.push(0.0);
        }
        self.prev_net = Some((s.net_rx, s.net_tx, at));
        self.last = Some(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percent_matches_docker_cli() {
        // 20 ms of container CPU over 1 s of system time on 4 CPUs (4e9 ns of system time).
        let p = cpu_percent(120_000_000, 100_000_000, 8_000_000_000, 4_000_000_000, 4);
        assert!((p - 2.0).abs() < 1e-9, "{p}");
    }

    #[test]
    fn cpu_percent_without_deltas_is_zero() {
        assert_eq!(cpu_percent(10, 10, 100, 50, 4), 0.0);
        assert_eq!(cpu_percent(20, 10, 100, 100, 4), 0.0);
        // Counters that went backwards (container restarted) never underflow.
        assert_eq!(cpu_percent(5, 10, 100, 50, 4), 0.0);
    }

    #[test]
    fn series_is_bounded() {
        let mut s = Series::default();
        for i in 0..(HISTORY_LEN * 3) {
            s.push(i as f32);
        }
        assert_eq!(s.points.len(), HISTORY_LEN);
        assert_eq!(s.last(), (HISTORY_LEN * 3 - 1) as f32);
        assert_eq!(s.max(), (HISTORY_LEN * 3 - 1) as f32);
    }

    #[test]
    fn net_rate_uses_elapsed_time() {
        let mut h = StatsHistory::default();
        let mut s = StatsSample {
            net_rx: 1000,
            net_tx: 0,
            ..Default::default()
        };
        h.push(s, 10.0);
        assert_eq!(h.net_rx_rate.last(), 0.0);
        s.net_rx = 3000;
        s.net_tx = 500;
        h.push(s, 12.0);
        assert_eq!(h.net_rx_rate.last(), 1000.0);
        assert_eq!(h.net_tx_rate.last(), 250.0);
        assert_eq!(h.last.unwrap().net_rx, 3000);
    }
}
