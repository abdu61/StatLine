//! Battery sampling. Returns `None` on desktops, which is expected.
//!
//! Percent, AC state and rate are cheap and read every tick. Health and
//! temperature need a device handle and IOCTLs, so they are cached for 30 s and
//! retried once a minute when the firmware does not expose them.

use statline_core::model::BatterySample;
use statline_win::metrics::battery::{self, BatteryDetails, BatteryReading};
use std::time::{Duration, Instant};

/// How often the battery device is queried for health and temperature.
const DETAILS_REFRESH: Duration = Duration::from_secs(30);
/// Retry a battery device that refused the IOCTLs at most this often.
const DETAILS_RETRY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct BatteryState {
    details: Option<BatteryDetails>,
    details_at: Option<Instant>,
    tried_at: Option<Instant>,
    unavailable: bool,
}

impl BatteryState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Force the health/temperature cache to refresh on the next sample.
    pub fn set_details_visible(&mut self, visible: bool) {
        if visible {
            self.details_at = None;
        }
    }

    pub fn sample(&mut self, now: Instant, with_details: bool) -> Option<BatterySample> {
        self.sample_with(now, with_details, battery::battery(), battery::details)
    }

    fn sample_with(
        &mut self,
        now: Instant,
        with_details: bool,
        reading: Option<BatteryReading>,
        query: impl FnOnce() -> Option<BatteryDetails>,
    ) -> Option<BatterySample> {
        let Some(reading) = reading else {
            // A replacement battery must not inherit the old pack's health,
            // cycle count, or retry delay. Desktops never open a device.
            *self = Self::default();
            return None;
        };
        if with_details {
            self.refresh_details(now, query);
        }
        let details = if with_details { self.details } else { None };

        Some(BatterySample {
            percent: reading.percent,
            on_ac: reading.on_ac,
            seconds_left: reading.seconds_left,
            rate_mw: reading.rate_mw,
            designed_mwh: details.and_then(|details| details.designed_mwh),
            full_mwh: details.and_then(|details| details.full_mwh),
            temperature_c: details.and_then(|details| details.temperature_c),
            cycle_count: details.and_then(|details| details.cycle_count),
        })
    }

    fn refresh_details(&mut self, now: Instant, query: impl FnOnce() -> Option<BatteryDetails>) {
        let stale = self
            .details_at
            .map(|at| now.duration_since(at) >= DETAILS_REFRESH)
            .unwrap_or(true);
        if !stale {
            return;
        }
        if self.unavailable {
            let retry = self
                .tried_at
                .map(|at| now.duration_since(at) >= DETAILS_RETRY)
                .unwrap_or(true);
            if !retry {
                return;
            }
        }

        self.tried_at = Some(now);
        self.details = query();
        self.details_at = self.details.map(|_| now);
        self.unavailable = self.details.is_none();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_is_optional_but_valid_when_present() {
        let mut state = BatteryState::new();
        if let Some(battery) = state.sample(Instant::now(), true) {
            assert!((0.0..=100.0).contains(&battery.percent));
            if let Some(health) = battery.health_percent() {
                assert!((0.0..=200.0).contains(&health));
            }
            if let Some(temperature) = battery.temperature_c {
                assert!((-20.0..=80.0).contains(&temperature));
            }
        }
    }

    #[test]
    fn missing_battery_skips_device_and_invalidates_cached_details() {
        let mut state = BatteryState::new();
        let now = Instant::now();
        let present = Some(BatteryReading::default());
        let pack = |cycles| {
            Some(BatteryDetails {
                cycle_count: Some(cycles),
                ..Default::default()
            })
        };
        let first = state.sample_with(now, true, present, || pack(700)).unwrap();
        let skip = || panic!("unexpected device query");
        let next = state.sample_with(now + Duration::from_secs(1), true, present, skip);
        assert_eq!(next, Some(first));
        assert!(
            state
                .sample_with(now + Duration::from_secs(2), true, None, skip)
                .is_none()
        );
        let replaced = state
            .sample_with(now + Duration::from_secs(3), true, present, || pack(10))
            .unwrap();
        assert_eq!(replaced.cycle_count, Some(10));
    }

    #[test]
    fn failed_detail_refresh_drops_stale_health_and_respects_retry_delay() {
        let mut state = BatteryState::new();
        let now = Instant::now();
        let present = Some(BatteryReading::default());
        state.sample_with(now, true, present, || {
            Some(BatteryDetails {
                cycle_count: Some(80),
                ..Default::default()
            })
        });
        let expired = now + DETAILS_REFRESH;
        let stale = state.sample_with(expired, true, present, || None).unwrap();
        assert_eq!(stale.cycle_count, None);
        let skip = || panic!("unexpected device query");
        assert_eq!(state.sample_with(expired, true, present, skip), Some(stale));
        assert!(state.sample_with(expired, true, None, skip).is_none());
        assert!(state.tried_at.is_none());
        assert!(!state.unavailable);
    }
}
