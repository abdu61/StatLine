//! Local transfer totals. Only the running GUI owns a writable checkpoint.
//! No process, endpoint, adapter name or traffic log is written.
use serde::{Deserialize, Serialize};
use statline_core::model::TransferTotals;
use statline_win::metrics::{memory::local_date, uptime_secs};
use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

type Pair = (u64, u64);
const PERIOD: Duration = Duration::from_secs(60);
const MAX_ADAPTERS: usize = 256;

#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    since: [u16; 3],
    boot: u64,
    disk: Option<Pair>,
    network: Option<Pair>,
    last_disk: Option<Pair>,
    adapters: BTreeMap<u64, Pair>,
}

fn accumulate(total: &mut Option<Pair>, before: Option<Pair>, next: Pair) {
    let acc = total.get_or_insert((0, 0));
    if let Some(prev) = before {
        // A reset starts a new baseline for that direction. Never charge
        // a device's entire pre-existing counter to the current interval.
        acc.0 = acc.0.saturating_add(next.0.saturating_sub(prev.0));
        acc.1 = acc.1.saturating_add(next.1.saturating_sub(prev.1));
    }
}

pub(crate) struct Recorder {
    ledger: Ledger,
    path: Option<PathBuf>,
    dirty: bool,
    saved: bool,
    attempted: Option<Instant>,
}

impl Recorder {
    pub fn new(path: Option<PathBuf>) -> Self {
        let boot = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .saturating_sub(uptime_secs());
        Self::load(path, boot)
    }

    fn load(mut path: Option<PathBuf>, boot: u64) -> Self {
        let mut saved = false;
        let mut ledger = Ledger {
            since: local_date(),
            boot,
            ..Default::default()
        };
        if let Some(file) = &path {
            let read = || -> io::Result<Ledger> {
                if fs::metadata(file)?.len() > 32768 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let data: Ledger = serde_json::from_slice(&fs::read(file)?)?;
                if data.adapters.len() > MAX_ADAPTERS
                    || !(1..=12).contains(&data.since[1])
                    || !(1..=31).contains(&data.since[2])
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(data)
            };
            match read() {
                Ok(data) => {
                    ledger = data;
                    saved = true;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    log::warn!("transfer totals unavailable ({e}), existing file left intact");
                    path = None;
                }
            }
        }
        // Same boot: raw counts also cover time while StatLine was closed.
        // A reboot or a sizeable clock correction invalidates only baselines.
        let new_boot = ledger.boot.abs_diff(boot) > 3;
        if new_boot {
            ledger.last_disk = None;
            ledger.adapters.clear();
            ledger.boot = boot;
        }
        Self {
            ledger,
            path,
            saved,
            dirty: new_boot,
            attempted: None,
        }
    }

    pub fn disk(&mut self, current: Option<Pair>) {
        if let Some(value) = current {
            let before = self.ledger.last_disk.replace(value);
            self.dirty |= before != current;
            accumulate(&mut self.ledger.disk, before, value);
        }
    }

    pub fn adapter(&mut self, id: u64, value: Pair) {
        let data = &mut self.ledger;
        if data.adapters.len() >= MAX_ADAPTERS && !data.adapters.contains_key(&id) {
            // Just the raw baselines are bounded. Keep totals on high-churn hosts.
            data.adapters.clear();
        }
        let before = data.adapters.insert(id, value);
        self.dirty |= before != Some(value);
        accumulate(&mut data.network, before, value);
    }

    pub fn snapshot(&mut self, now: Instant) -> TransferTotals {
        if self.path.is_some()
            && self.dirty
            && self
                .attempted
                .is_none_or(|t| now.saturating_duration_since(t) >= PERIOD)
        {
            self.attempted = Some(now);
            self.flush();
        }
        TransferTotals {
            disk: self.ledger.disk,
            network: self.ledger.network,
            since: self.ledger.since,
            saved: self.saved,
        }
    }

    fn flush(&mut self) {
        let Some(path) = self.path.as_ref().filter(|_| self.dirty) else {
            return;
        };
        let save = || -> io::Result<()> {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("tmp");
            fs::write(&tmp, serde_json::to_vec(&self.ledger)?)?;
            fs::rename(tmp, path)
        };
        match save() {
            Ok(()) => {
                self.dirty = false;
                self.saved = true;
            }
            Err(e) => {
                self.saved = false;
                log::warn!("could not save transfer totals: {e}");
            }
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persists_across_exit_rebases_on_boot_and_handles_missing_sources() {
        let root = std::env::temp_dir().join(format!(
            "statline-usage-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file = root.join("totals.json");
        let now = Instant::now();
        let mut a = Recorder::load(Some(file.clone()), 100);
        a.adapter(10, (100, 900));
        a.adapter(20, (30, 50));
        a.disk(Some((500, 400)));
        assert!(a.snapshot(now).saved);
        let first = fs::read(&file).unwrap();
        a.adapter(20, (40, 55));
        a.disk(Some((550, 450)));
        a.disk(None);
        assert_eq!(a.snapshot(now).disk, Some((50, 50)));
        assert_eq!(
            first,
            fs::read(&file).unwrap(),
            "throttle checkpoint writes"
        );
        drop(a);
        let mut b = Recorder::load(Some(file.clone()), 101);
        b.adapter(10, (110, 940));
        b.disk(Some((600, 500)));
        assert_eq!(b.snapshot(now).network, Some((20, 45)));
        assert_eq!(b.snapshot(now).disk, Some((100, 100)));
        drop(b);
        let mut c = Recorder::load(Some(file.clone()), 5000);
        c.disk(Some((99999, 99999)));
        c.adapter(10, (99999, 99999));
        assert_eq!(c.snapshot(now).disk, Some((100, 100)));
        assert_eq!(c.snapshot(now).network, Some((20, 45)));
        c.adapter(10, (2, 100000));
        assert_eq!(c.snapshot(now).network, Some((20, 46)));
        drop(c);
        fs::write(&file, b"bad").unwrap();
        let mut bad = Recorder::load(Some(file.clone()), 5000);
        bad.disk(Some((10, 20)));
        assert!(!bad.snapshot(now).saved);
        drop(bad);
        assert_eq!(fs::read(&file).unwrap(), b"bad");
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn saturates_instead_of_wrapping() {
        let mut count = Some((u64::MAX - 5, 0));
        accumulate(&mut count, Some((20, 10)), (30, 5));
        assert_eq!(count, Some((u64::MAX, 0)));
    }
}
