//! On-demand bounds for the actual XAML controls, independent of Explorer's
//! proxy HWNDs. No names, values, process details or text are requested.
use super::{Placement, Slot, TaskbarGeometry};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    AutomationElementMode_None, CUIAutomation, IUIAutomation, TreeScope_Descendants,
    UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_ListItemControlTypeId, UIA_SplitButtonControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_BUTTONS_READY: u32 = WM_APP + 42;

#[derive(Default)]
pub struct ButtonProbe {
    running: Option<(TaskbarGeometry, Receiver<Vec<RECT>>)>,
    cache: Option<(TaskbarGeometry, Instant, Vec<RECT>)>,
}

impl ButtonProbe {
    /// No COM call, join or blocking wait on the strip thread. At most one
    /// lookup is in flight even if Explorer hangs or is animating the bar.
    pub fn slot(
        &mut self,
        bar: TaskbarGeometry,
        side: Placement,
        desired: i32,
        previous: Option<RECT>,
        notify: HWND,
    ) -> Option<Slot> {
        if !bar.usable() {
            return None;
        }
        if let Some(slot) = bar.spacious_right(desired, side) {
            return Some(slot);
        }
        if let Some((key, rx)) = &self.running {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    self.cache = Some((*key, Instant::now(), result.unwrap_or_default()));
                    self.running = None;
                }
            }
        }
        let current = self.cache.as_ref().filter(|(key, _, _)| *key == bar);
        // Also reconcile fixed-width proxy layouts where button changes do
        // not resize the proxy. A failed lookup retries sooner.
        let stale = current.is_none_or(|(_, at, buttons)| {
            at.elapsed() >= Duration::from_secs(if buttons.is_empty() { 5 } else { 20 })
        });
        if stale && self.running.is_none() {
            let (tx, rx) = mpsc::channel();
            let shell = bar.taskbar.0 as usize;
            let target = notify.0 as usize;
            let spawn = std::thread::Builder::new()
                .name("taskbar bounds".into())
                .spawn(move || {
                    let rects = read_buttons(shell).unwrap_or_default();
                    if tx.send(rects).is_ok() {
                        // SAFETY: a notification without pointers or payload. A
                        // destroyed strip will drop the receiver and/or message.
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(target as _)),
                                WM_BUTTONS_READY,
                                Default::default(),
                                Default::default(),
                            );
                        }
                    }
                });
            if spawn.is_ok() {
                self.running = Some((bar, rx));
            }
        }
        bar.gap(&current?.2, desired, side, previous)
    }
}

fn read_buttons(shell: usize) -> windows::core::Result<Vec<RECT>> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: created after successful initialization on this same
            // worker, and dropped after every COM object below.
            unsafe {
                CoUninitialize();
            }
        }
    }
    // SAFETY: fresh MTA worker. All UIA references stay on it. The shell HWND
    // is only an identifier and ElementFromHandle validates it. Cached properties
    // are read only for the type ids requested in this one batch.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = uia.ElementFromHandle(HWND(shell as _))?;
        let cache = uia.CreateCacheRequest()?;
        cache.SetAutomationElementMode(AutomationElementMode_None)?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
        cache.AddProperty(UIA_ControlTypePropertyId)?;
        let elements =
            root.FindAllBuildCache(TreeScope_Descendants, &uia.CreateTrueCondition()?, &cache)?;
        let count = elements.Length()?;
        let mut bounds = Vec::new();
        if count > 512 {
            return Ok(bounds);
        }
        for index in 0..count {
            let element = elements.GetElement(index)?;
            let kind = element.CachedControlType()?;
            if [
                UIA_ButtonControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_EditControlTypeId,
                UIA_SplitButtonControlTypeId,
            ]
            .contains(&kind)
            {
                let rect = element.CachedBoundingRectangle()?;
                if rect.left < rect.right && rect.top < rect.bottom {
                    bounds.push(rect);
                }
            }
        }
        bounds.sort_unstable_by_key(|r| r.left);
        Ok(bounds)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires an interactive desktop with Explorer"]
    fn inspect_live_buttons() {
        let bar = crate::taskbar::primary().unwrap();
        let buttons = std::thread::spawn({
            let h = bar.taskbar.0 as usize;
            move || super::read_buttons(h)
        })
        .join()
        .unwrap()
        .unwrap();
        println!(
            "{} buttons; left slot {:?}",
            buttons.len(),
            bar.gap(&buttons, 214, super::Placement::Left, None)
        );
        assert!(!buttons.is_empty());
    }
}
