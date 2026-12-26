//! Finding and measuring the Windows 11 taskbar.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowRect, IsWindowVisible,
};
use windows::core::{PCWSTR, w};

/// Which side of the taskbar the strip sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placement {
    #[default]
    Right,
    Left,
}

/// Everything the strip needs to place itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaskbarGeometry {
    pub taskbar: HWND,
    /// Full taskbar rectangle in physical pixels.
    pub rect: RECT,
    /// Left edge of the notification area, in physical pixels.
    pub tray_left: i32,
    /// Right edge of the Start button, when the shell exposes it.
    pub start_right: Option<i32>,
    /// Edges of the application-button group (`ReBarWindow32`), when present.
    pub app_left: Option<i32>,
    pub app_right: Option<i32>,
    /// Windows 11 taskbar alignment. `true` means centred.
    pub centered: bool,
    pub dpi: u32,
}

impl TaskbarGeometry {
    pub fn height(&self) -> i32 {
        self.rect.bottom - self.rect.top
    }

    fn usable(&self) -> bool {
        let h = self.height();
        h >= self.dip(26) && self.rect.right - self.rect.left > h && self.tray_left > self.rect.left
    }

    fn dip(&self, value: i32) -> i32 {
        (value * self.dpi as i32 + 48) / 96
    }

    // ReBarWindow32 is a proxy on Windows 11. It can exclude search, task view
    // and several pinned items. Only bypass the XAML query with ample clearance.
    fn spacious_right(&self, desired: i32, side: Placement) -> Option<Slot> {
        if self.centered || side != Placement::Right {
            return None;
        }
        let left = self
            .app_right?
            .max(self.start_right.unwrap_or(self.rect.left))
            + self.dip(512);
        let right = self.tray_left - self.dip(4);
        (right - left >= desired).then_some(Slot { left, right })
    }

    fn gap(
        &self,
        buttons: &[RECT],
        desired: i32,
        side: Placement,
        previous: Option<RECT>,
    ) -> Option<Slot> {
        if !self.usable() {
            return None;
        }
        let padding = self.dip(4);
        let mut cursor = self.rect.left;
        let mut occupied = 0;
        let mut best: Option<Slot> = None;
        let mut consider = |from, to| {
            let slot = Slot {
                left: from + padding,
                right: to - padding,
            };
            if slot.width() <= 0 {
                return;
            }
            // Prefer the requested edge when both sides fit. Require a little
            // extra space to jump back after a squeeze or a tray animation.
            let score = |s: Slot| {
                let keep = previous.is_some_and(|r| s.left <= r.left && s.right >= r.right);
                let slack = if keep { self.dip(8) } else { 0 };
                let edge = match side {
                    Placement::Left => -s.left,
                    Placement::Right => s.right,
                };
                ((s.width() + slack).min(desired + self.dip(8)), edge)
            };
            if best.is_none_or(|b| score(slot) > score(b)) {
                best = Some(slot);
            }
        };
        // Bounds are sorted by the worker. Touching or overlapping controls
        // (including nested ones) form a single occupied interval.
        for b in buttons {
            if b.bottom <= self.rect.top
                || b.top >= self.rect.bottom
                || b.right <= cursor
                || b.left >= self.tray_left
                || b.left >= b.right
            {
                continue;
            }
            if self.centered || occupied > 0 {
                consider(cursor, b.left);
            }
            occupied += b.right.min(self.tray_left) - b.left.max(cursor);
            cursor = b.right;
        }
        // Never treat a missing/partial accessibility tree as an empty bar.
        let proxy_width = self
            .app_right
            .zip(self.app_left)
            .map_or(0, |(r, l)| r - l)
            .min(self.dip(320));
        if occupied < self.dip(24) || occupied + self.dip(8) < proxy_width {
            return None;
        }
        consider(cursor, self.tray_left);
        best
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub left: i32,
    pub right: i32,
}

impl Slot {
    pub fn width(self) -> i32 {
        self.right - self.left
    }
    pub fn anchor(self, width: i32, placement: Placement) -> i32 {
        match placement {
            Placement::Left => self.left,
            Placement::Right => self.right - width,
        }
    }
}

mod buttons;
pub use buttons::{ButtonProbe, WM_BUTTONS_READY};

/// Measure the primary taskbar, or `None` when the shell is not available.
pub fn primary() -> Option<TaskbarGeometry> {
    // SAFETY: plain window lookups; no pointers leave this function.
    unsafe {
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        if taskbar.is_invalid() || !IsWindowVisible(taskbar).as_bool() {
            return None;
        }

        let mut rect = RECT::default();
        GetWindowRect(taskbar, &mut rect).ok()?;

        let tray =
            FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None).unwrap_or_default();
        let mut tray_rect = RECT::default();
        if !tray.is_invalid() {
            let _ = GetWindowRect(tray, &mut tray_rect);
        }

        // If the tray cannot be measured (some secondary taskbars), reserve a
        // conservative band at the right edge instead of guessing zero.
        let tray_left = if tray_rect.left > rect.left {
            tray_rect.left
        } else {
            rect.right - (rect.bottom - rect.top) * 6
        };

        let start = FindWindowExW(Some(taskbar), None, w!("Start"), None).unwrap_or_default();
        let mut start_rect = RECT::default();
        let start_right = if !start.is_invalid() && GetWindowRect(start, &mut start_rect).is_ok() {
            (start_rect.right > rect.left).then_some(start_rect.right)
        } else {
            None
        };

        let rebar =
            FindWindowExW(Some(taskbar), None, w!("ReBarWindow32"), None).unwrap_or_default();
        let mut rebar_rect = RECT::default();
        let (app_left, app_right) =
            if !rebar.is_invalid() && GetWindowRect(rebar, &mut rebar_rect).is_ok() {
                (
                    Some(rebar_rect.left).filter(|left| *left >= rect.left),
                    Some(rebar_rect.right).filter(|right| *right <= rect.right),
                )
            } else {
                (None, None)
            };

        let centered = taskbar_centered().unwrap_or_else(|| {
            // Fallback: a group whose centre is near the taskbar centre is the
            // Windows 11 centred layout.
            match (app_left, app_right) {
                (Some(left), Some(right)) => {
                    let group = (left + right) / 2;
                    let middle = (rect.left + rect.right) / 2;
                    (group - middle).abs() < (rect.right - rect.left) / 5
                }
                _ => false,
            }
        });

        let dpi = GetDpiForWindow(taskbar);
        Some(TaskbarGeometry {
            taskbar,
            rect,
            tray_left,
            start_right,
            app_left,
            app_right,
            centered,
            dpi: if dpi == 0 { 96 } else { dpi },
        })
    }
}

/// Windows 11 taskbar alignment from `TaskbarAl` (0 = left, 1 = centre).
///
/// `None` on builds that do not expose the value; callers then infer from the
/// application group's position.
pub fn taskbar_centered() -> Option<bool> {
    const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    const TASKBAR_AL: PCWSTR = w!("TaskbarAl");

    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: static key/value names; `value` and `size` are valid DWORD
    // out-parameters.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            ADVANCED,
            TASKBAR_AL,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(value != 0)
}

/// The primary taskbar window handle, without the geometry walk.
///
/// `primary()` reads the registry and measures several children, so callers that
/// only need the handle (a cheap `GetWindowRect` to notice a move) should use
/// this instead.
pub fn taskbar_window() -> Option<HWND> {
    // SAFETY: plain window lookup; no pointers escape.
    let taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()?;
    (!taskbar.is_invalid()).then_some(taskbar)
}

/// True when the shell is currently animating the taskbar out of view.
pub fn is_hidden(taskbar: HWND) -> bool {
    // SAFETY: a window handle from `primary()`; visibility is a cheap query.
    unsafe {
        let mut rect = RECT::default();
        if !IsWindowVisible(taskbar).as_bool() || GetWindowRect(taskbar, &mut rect).is_err() {
            return true;
        }
        // Auto-hide leaves a narrow activation edge on screen even though
        // IsWindowVisible remains true. Do not put a topmost strip there.
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST),
            &mut info,
        )
        .as_bool()
            && (rect.top < info.rcMonitor.top || rect.bottom > info.rcMonitor.bottom)
    }
}

/// True when a fullscreen app, video or presentation owns the screen.
///
/// `SHQueryUserNotificationState` is the documented, cheap way to ask; Windows
/// itself uses it to suppress notifications during games and videos.
pub fn fullscreen_active() -> bool {
    // SAFETY: no arguments, no pointers.
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => {
            state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(centered: bool) -> TaskbarGeometry {
        TaskbarGeometry {
            taskbar: HWND::default(),
            rect: bounds(0, 1200),
            tray_left: 1000,
            start_right: Some(48),
            app_left: Some(48),
            app_right: Some(348),
            centered,
            dpi: 96,
        }
    }
    fn bounds(left: i32, right: i32) -> RECT {
        RECT {
            left,
            right,
            top: 1032,
            bottom: 1080,
        }
    }

    #[test]
    fn centered_respects_widgets_tray_and_both_placement_preferences() {
        let bar = bar(true);
        let buttons = [
            bounds(0, 116),
            bounds(344, 400),
            bounds(392, 750),
            bounds(1000, 1200),
        ];
        assert_eq!(
            bar.gap(&buttons, 210, Placement::Left, None),
            Some(Slot {
                left: 120,
                right: 340
            })
        );
        assert_eq!(
            bar.gap(&buttons, 210, Placement::Right, None),
            Some(Slot {
                left: 754,
                right: 996
            })
        );
        let tight = [bounds(0, 120), bounds(440, 944)];
        assert_eq!(
            bar.gap(&tight, 210, Placement::Right, None),
            Some(Slot {
                left: 124,
                right: 436
            })
        );
    }
    #[test]
    fn never_uses_start_or_clicks_through_a_crowded_bar() {
        let bar = bar(false);
        let buttons = [bounds(80, 910)];
        let slot = bar.gap(&buttons, 210, Placement::Left, None).unwrap();
        assert_eq!(slot.width(), 82);
        assert_eq!(slot.anchor(66, Placement::Left), 914);
        assert_eq!(slot.anchor(66, Placement::Right), 930);
        for controls in [vec![], vec![bounds(0, 48)], vec![bounds(0, 1000)]] {
            assert!(bar.gap(&controls, 210, Placement::Left, None).is_none());
        }
    }
    #[test]
    fn near_the_threshold_preserve_the_previous_safe_side() {
        let bar = bar(true);
        assert_eq!(
            bar.gap(
                &[bounds(300, 780)],
                210,
                Placement::Right,
                Some(bounds(86, 296))
            )
            .unwrap()
            .left,
            4
        );
        assert_eq!(
            bar.gap(
                &[bounds(300, 750)],
                210,
                Placement::Right,
                Some(bounds(86, 296))
            )
            .unwrap()
            .left,
            754
        );
    }
    #[test]
    fn negative_origin_fractional_dpi_and_no_room() {
        let mut bar = bar(true);
        bar.dpi = 144;
        bar.rect = bounds(-1200, 0);
        bar.tray_left = -200;
        assert_eq!(
            bar.gap(&[bounds(-980, -300)], 200, Placement::Right, None),
            Some(Slot {
                left: -1194,
                right: -986
            })
        );
        bar.rect.bottom = 1064;
        assert!(!bar.usable());
        bar.rect = bounds(0, 48);
        bar.rect.top = 0;
        assert!(!bar.usable());
    }
    #[test]
    fn fast_path_requires_clearance_and_left_aligned_start() {
        let bar = bar(false);
        assert!(bar.spacious_right(120, Placement::Right).is_some());
        assert!(bar.spacious_right(220, Placement::Right).is_none());
        assert!(bar.spacious_right(100, Placement::Left).is_none());
        assert!(
            super::tests::bar(true)
                .spacious_right(100, Placement::Right)
                .is_none()
        );
    }
}
