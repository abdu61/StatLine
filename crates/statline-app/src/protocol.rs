//! Taskbar Widgets protocol: shares the space beside the tray with other apps.
//! <https://github.com/Tsprnay/taskbar-widgets-protocol>
//!
//! Registry reads and taskbar measurements run on their own thread. Measuring
//! waits for Explorer, and Explorer can wait for the strip, its child window.

use statline_win::{HWND, strip_window};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use taskbar_widgets::layout::MAX_WIDTH;
use taskbar_widgets::{Measurer, Place, Taskbar, Widget};

const ID: &str = "abdu61.statline";
/// The tray moves without a registry change, so look again after this long.
const TICK: Duration = Duration::from_secs(1);

/// Where the protocol puts the strip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Spot {
    /// No place yet: the strip anchors to the tray by itself.
    #[default]
    Unknown,
    /// Hidden by the user, or there is no room left.
    Hidden,
    /// Right edge in screen coordinates.
    Right(i32),
}

#[derive(Default)]
struct State {
    /// Strip width in logical pixels. `None` while it is not beside the tray.
    want: Option<u32>,
    /// Strip window to wake when the spot changes.
    strip: isize,
    spot: Spot,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Protocol {
    shared: Arc<Shared>,
    done: Option<Receiver<()>>,
}

impl Protocol {
    pub fn start() -> Self {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = sync_channel(1);
        let worker = shared.clone();
        let thread = std::thread::Builder::new()
            .name("taskbar-widgets".into())
            .spawn(move || run(&worker, &tx));
        if let Err(error) = &thread {
            log::warn!("taskbar widgets thread unavailable: {error}");
        }
        Self {
            shared,
            done: thread.is_ok().then_some(rx),
        }
    }

    /// Publish the strip width in physical pixels, or `None` to leave the row.
    pub fn set_want(&self, strip: HWND, width: Option<i32>, dpi: u32) {
        let want = width.and_then(|width| logical_width(width, dpi));
        let mut state = self.shared.lock();
        state.strip = strip.0 as isize;
        if state.want != want {
            state.want = want;
            if want.is_none() {
                state.spot = Spot::Unknown;
            }
            self.shared.changed.notify_one();
        }
    }

    pub fn spot(&self) -> Spot {
        self.shared.lock().spot
    }
}

impl Drop for Protocol {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_one();
        // The thread may be waiting for Explorer. If it is late, the other apps
        // notice that this process is gone.
        if let Some(done) = &self.done {
            let _ = done.recv_timeout(Duration::from_millis(1500));
        }
    }
}

/// Physical pixels to logical ones, rounded up. `None` when the strip is empty
/// or wider than the protocol allows.
fn logical_width(width: i32, dpi: u32) -> Option<u32> {
    let width = u32::try_from(width).ok().filter(|width| *width > 0)?;
    let logical = (width * 96).div_ceil(dpi.max(1));
    // Both edges of a place are rounded, which can take a pixel off between
    // whole scales.
    let logical = logical + u32::from(dpi % 96 != 0);
    (logical <= MAX_WIDTH).then_some(logical)
}

fn run(shared: &Shared, done: &SyncSender<()>) {
    if let Err(error) = follow(shared) {
        log::warn!("taskbar widgets protocol unavailable: {error}");
        shared.lock().spot = Spot::Unknown;
    }
    let _ = done.send(());
}

fn follow(shared: &Shared) -> std::io::Result<()> {
    let mut widget: Option<Widget> = None;
    let mut measurer: Option<(isize, Measurer)> = None;
    let mut joined: Option<String> = None;
    loop {
        let want = {
            let mut state = shared.lock();
            if state.want.is_none() {
                // Not beside the tray: unregister and sleep until that changes.
                drop(state);
                leave(&mut widget, &mut joined);
                state = shared.lock();
                while state.want.is_none() && !state.stop {
                    state = shared
                        .changed
                        .wait(state)
                        .unwrap_or_else(|e| e.into_inner());
                }
            }
            if state.stop {
                break;
            }
            state.want
        };
        let (Some(want), Some(bar)) = (want, Taskbar::main()) else {
            // Explorer is restarting.
            std::thread::sleep(TICK);
            continue;
        };
        if widget.is_none() {
            widget = Some(Widget::register(ID)?);
        }
        let Some(widget) = widget.as_ref() else {
            continue;
        };
        if let Some(old) = joined.take_if(|old| old != bar.monitor()) {
            let _ = widget.remove_monitor(&old);
        }
        // The strip cannot shrink, so the least width is the same.
        let _ = widget.set_width(bar.monitor(), want, want);
        joined.get_or_insert_with(|| bar.monitor().to_string());

        let snapshot = widget.snapshot();
        let layout = snapshot.layout(bar.monitor());
        let mut tray = bar.tray_left();
        if layout.is_leader(ID) {
            let key = bar.hwnd() as isize;
            if measurer.as_ref().is_some_and(|(old, _)| *old != key) {
                measurer = None;
            }
            let (_, measurer) = measurer.get_or_insert_with(|| (key, Measurer::default()));
            if let Some(measure) = measurer.update(&bar, &snapshot) {
                let _ = widget.set_space(bar.monitor(), measure.space, measure.reserved);
                tray = tray.or(Some(measure.tray_left));
            }
        }
        let spot = match (layout.place(ID), tray) {
            (Place::Hidden, _) => Spot::Hidden,
            (Place::At(slot), Some(tray)) => Spot::Right(bar.rect(tray, &slot).right),
            _ => Spot::Unknown,
        };
        {
            let mut state = shared.lock();
            if state.want.is_some() && state.spot != spot {
                state.spot = spot;
                strip_window::wake(HWND(state.strip as _));
            }
        }
        widget.wait(&snapshot, TICK);
    }
    leave(&mut widget, &mut joined);
    Ok(())
}

/// Dropping the widget removes its process from the registry.
fn leave(widget: &mut Option<Widget>, joined: &mut Option<String>) {
    if let (Some(widget), Some(monitor)) = (widget.take(), joined.take()) {
        let _ = widget.remove_monitor(&monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_is_rounded_up_to_logical_pixels() {
        assert_eq!(logical_width(268, 96), Some(268));
        assert_eq!(logical_width(401, 192), Some(201));
        // 268 / 1.25 = 214.4, then the spare pixel.
        assert_eq!(logical_width(268, 120), Some(216));
    }

    #[test]
    fn empty_and_oversized_strips_stay_out() {
        assert_eq!(logical_width(0, 96), None);
        assert_eq!(logical_width(-5, 96), None);
        assert_eq!(logical_width(600, 96), Some(600));
        assert_eq!(logical_width(601, 96), None);
    }
}
