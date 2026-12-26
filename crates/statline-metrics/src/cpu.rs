//! CPU percentage math.
//!
//! Windows reports `kernel` time that **includes** idle time, so the busy
//! fraction is `(kernel + user - idle) / (kernel + user)`. Getting this wrong
//! is the classic way to report ~2Ã— the real load, so the rule is asserted in
//! tests with hand-computed values.

use statline_win::metrics::CpuTimes;

/// Convert Windows' interval performance ratio to MHz. Discard bad
/// baselines and implausible samples without capping genuine boost.
fn effective_mhz(base: u32, performance: f64) -> Option<u32> {
    let mhz = (f64::from(base) * performance / 100.0).round();
    (1.0..=10_000.0).contains(&mhz).then_some(mhz as u32)
}

/// Replace only valid readings, keeping the power API fallback for parked
/// cores. Prefer the system-wide active-time ratio to an unweighted mean.
pub(crate) fn clocks(
    mut power: Vec<u32>,
    base: Option<u32>,
    performance: Option<(Option<f64>, &[f64])>,
) -> (Option<u32>, Vec<u32>) {
    let mut speed = None;
    if let (Some(base), Some((total, cores))) = (base, performance) {
        speed = total.and_then(|ratio| effective_mhz(base, ratio));
        if power.is_empty() {
            power.resize(cores.len(), 0);
        }
        for (clock, &ratio) in power.iter_mut().zip(cores) {
            if let Some(mhz) = effective_mhz(base, ratio) {
                *clock = mhz;
            }
        }
    }
    (
        speed.or_else(|| statline_win::metrics::average_mhz(&power)),
        power,
    )
}

/// Busy percentage between two readings, or `None` when the delta is unusable.
///
/// Returns `None` for the first sample, for a zero-length interval (the timer
/// fired twice within the same tick), and for counter wraparound or a
/// sleep/resume jump backwards.
pub fn busy_percent(previous: CpuTimes, current: CpuTimes) -> Option<f32> {
    let idle = current.idle.checked_sub(previous.idle)?;
    let kernel = current.kernel.checked_sub(previous.kernel)?;
    let user = current.user.checked_sub(previous.user)?;

    // `kernel` already contains `idle`; total elapsed processor time is
    // kernel + user, of which `idle` was spent idling.
    let total = kernel.saturating_add(user);
    if total == 0 {
        return None;
    }

    let busy = total.saturating_sub(idle);
    Some((busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32)
}

/// Busy percentages for a set of cores, pairwise against the previous reading.
///
/// Preserve logical indices for the clock grid. With no per-slot missing value
/// in the snapshot, discard a bad interval instead of shifting later readings.
pub fn per_core_percent(previous: &[CpuTimes], current: &[CpuTimes]) -> Vec<f32> {
    previous
        .iter()
        .zip(current.iter())
        .map(|(before, after)| busy_percent(*before, *after))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

/// Exponential moving average used for the 1/5/15 minute CPU figures.
///
/// `elapsed_secs` is the real gap between samples, so a changed interval or a
/// sleep/resume gap does not skew the average the way a fixed tick would.
pub fn smooth(previous: f32, current: f32, elapsed_secs: f32, tau_secs: f32) -> f32 {
    if tau_secs <= 0.0 {
        return current.clamp(0.0, 100.0);
    }
    let alpha = 1.0 - (-elapsed_secs.max(0.0) / tau_secs).exp();
    (previous + (current - previous) * alpha).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(idle: u64, kernel: u64, user: u64) -> CpuTimes {
        CpuTimes { idle, kernel, user }
    }

    #[test]
    fn boost_is_independent_of_busy_time_and_keeps_the_windows_total() {
        let measured = Some((Some(156.25), &[190.0, 42.0][..]));
        assert_eq!(
            clocks(vec![2000, 2000], Some(2000), measured),
            (Some(3125), vec![3800, 840])
        );
        assert_eq!(
            clocks(vec![], Some(2000), measured),
            (Some(3125), vec![3800, 840])
        );
        assert_eq!(effective_mhz(1996, 100.0), Some(1996));
    }

    #[test]
    fn clocks_preserve_slots_and_reject_invalid_feedback() {
        let power = vec![2000, 1500, 0];
        let feedback = Some((Some(f64::NAN), &[0.0, 160.0, f64::INFINITY][..]));
        assert_eq!(
            clocks(power.clone(), Some(2000), feedback),
            (Some(2600), vec![2000, 3200, 0])
        );
        assert_eq!(
            clocks(power.clone(), None, feedback),
            (Some(1750), power.clone())
        );
        assert_eq!(clocks(power.clone(), Some(2000), None), (Some(1750), power));
        assert_eq!(clocks(vec![], None, None), (None, vec![]));
        assert_eq!(effective_mhz(2000, -1.0), None);
        assert_eq!(effective_mhz(2000, 9999.0), None);
    }

    #[test]
    fn smoothing_moves_towards_the_current_value() {
        let next = smooth(20.0, 60.0, 1.0, 60.0);
        assert!(next > 20.0 && next < 60.0);
        assert!((next - 20.65).abs() < 0.1);
    }

    #[test]
    fn a_long_gap_jumps_to_the_current_value() {
        assert!((smooth(20.0, 60.0, 600.0, 60.0) - 60.0).abs() < 0.01);
    }

    #[test]
    fn smoothed_values_are_clamped() {
        assert_eq!(smooth(0.0, 200.0, 1000.0, 60.0), 100.0);
    }

    #[test]
    fn half_busy() {
        // 100 ticks elapsed: 50 idle, 50 busy.
        let before = times(100, 200, 100);
        let after = times(150, 250, 150);
        assert_eq!(busy_percent(before, after), Some(50.0));
    }

    #[test]
    fn fully_busy_when_idle_does_not_advance() {
        let before = times(100, 100, 100);
        let after = times(100, 150, 150);
        assert_eq!(busy_percent(before, after), Some(100.0));
    }

    #[test]
    fn fully_idle() {
        let before = times(100, 100, 100);
        let after = times(200, 200, 100);
        assert_eq!(busy_percent(before, after), Some(0.0));
    }

    #[test]
    fn kernel_time_already_includes_idle() {
        // If kernel did NOT include idle, this delta (idle +100, kernel +100,
        // user +0) would be 50 %. Including idle makes it 0 %.
        let before = times(0, 0, 0);
        let after = times(100, 100, 0);
        assert_eq!(busy_percent(before, after), Some(0.0));
    }

    #[test]
    fn zero_interval_is_no_sample() {
        let before = times(100, 200, 100);
        assert_eq!(busy_percent(before, before), None);
    }

    #[test]
    fn backwards_counters_are_no_sample() {
        let before = times(200, 400, 200);
        let after = times(100, 200, 100);
        assert_eq!(busy_percent(before, after), None);
    }

    #[test]
    fn per_core_skips_mismatched_entries() {
        let previous = vec![times(0, 0, 0), times(0, 0, 0), times(0, 0, 0)];
        let current = vec![times(50, 100, 0), times(0, 100, 0)];
        let result = per_core_percent(&previous, &current);
        assert_eq!(result, vec![50.0, 100.0]);
    }

    #[test]
    fn bad_middle_delta_never_assigns_core_two_load_to_core_one() {
        let before = [times(0, 0, 0); 3];
        let after = [times(50, 100, 0), before[1], times(0, 100, 0)];
        assert!(per_core_percent(&before, &after).is_empty());
    }

    #[test]
    fn percentages_stay_in_range() {
        let before = times(0, 0, 0);
        let after = times(u64::MAX, u64::MAX, u64::MAX);
        let value = busy_percent(before, after).expect("sample");
        assert!((0.0..=100.0).contains(&value));
    }
}
