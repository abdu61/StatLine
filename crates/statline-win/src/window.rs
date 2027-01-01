//! Minimal message window and message loop.
//!
//! StatLine's main window is invisible: all user-facing surfaces are created
//! on demand (taskbar strip, flyout, dashboard). This window exists to receive
//! tray callbacks and app-wide notifications.

use crate::to_wide;
use std::ffi::OsStr;
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, HCURSOR,
    IDC_ARROW, IDC_HAND, LoadCursorW, MB_ICONINFORMATION, MB_OK, MSG, MessageBoxW, RegisterClassW,
    RegisterWindowMessageW, SetCursor, TranslateMessage, WINDOW_EX_STYLE, WNDCLASSW, WNDPROC,
    WS_OVERLAPPED,
};
use windows::core::{PCWSTR, Result, w};

/// A hidden top-level window used as the app's event sink.
pub struct MessageWindow {
    hwnd: HWND,
}

pub fn shift_pressed() -> bool {
    // SAFETY: VK_SHIFT is a virtual key code and no memory is borrowed.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0 }
}

/// DefWindowProc restores the class cursor on entry into the client area.
/// Without one, a resize cursor can remain active after leaving the border.
pub(crate) fn arrow_cursor() -> HCURSOR {
    // SAFETY: IDC_ARROW is a predefined resource. Windows owns the shared cursor.
    unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default()
}

/// During WM_SETCURSOR, return true only when the hand cursor was selected.
pub fn set_hand_cursor() -> bool {
    // SAFETY: IDC_HAND is a predefined resource and the system owns its handle.
    let Ok(hand) = (unsafe { LoadCursorW(None, IDC_HAND) }) else {
        return false;
    };
    // SAFETY: the system cursor is valid for the UI thread and remains shared.
    unsafe { SetCursor(Some(hand)) };
    true
}

/// WM_SETCURSOR contains a hit-test code rather than client coordinates.
pub fn client_cursor_position(hwnd: HWND) -> Option<(f32, f32)> {
    let mut point = POINT::default();
    // SAFETY: point is writable for both synchronous calls. An invalid HWND
    // makes ScreenToClient fail, so its output is used only on success.
    unsafe {
        GetCursorPos(&mut point).ok()?;
        ScreenToClient(hwnd, &mut point)
            .as_bool()
            .then_some((point.x as f32, point.y as f32))
    }
}

pub fn post_menu_command(hwnd: HWND, command: WPARAM) -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_COMMAND};
    // SAFETY: this forwards only a menu ID to the app's message window, with no pointers.
    unsafe { PostMessageW(Some(hwnd), WM_COMMAND, command, LPARAM(0)) }
}

/// A second launch should bring the running monitor into view.
pub fn request_dashboard(class_name: &str) -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class = to_wide(OsStr::new(class_name));
    // SAFETY: class is NUL-terminated and live. No title filter is needed.
    let hwnd = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }?;
    post_menu_command(hwnd, WPARAM(crate::menus::MENU_DASHBOARD as usize))
}

impl MessageWindow {
    /// Register the window class (idempotent) and create the window.
    pub fn create(class_name: &str, title: &str, wndproc: WNDPROC) -> Result<Self> {
        let class_wide = to_wide(OsStr::new(class_name));
        // SAFETY: converting an opaque module handle; `GetModuleHandleW(None)`
        // returns the current executable's handle.
        let instance = unsafe { GetModuleHandleW(None)? };

        let class = WNDCLASSW {
            lpfnWndProc: wndproc,
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        // SAFETY: `class` is fully initialized and its string pointers remain
        // valid for the duration of the call; the system copies the strings.
        let atom = unsafe { RegisterClassW(&class) };
        if atom == 0 {
            let err = windows::core::Error::from_thread();
            // Re-registering an existing class is fine.
            let code = (err.code().0 as u32) & 0xFFFF;
            if code != 1410 {
                return Err(err);
            }
        }

        let title_wide = to_wide(OsStr::new(title));
        // SAFETY: class name and title are NUL-terminated and outlive the call.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }?;

        Ok(Self { hwnd })
    }

    /// Raw handle, for calls that require one (tray, messages).
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Run the blocking message loop until `WM_QUIT`.
    pub fn run_message_loop() -> Result<i32> {
        let mut msg = MSG::default();
        loop {
            // SAFETY: `msg` is a valid MSG owned by this stack frame.
            let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            match result.0 {
                -1 => return Err(windows::core::Error::from_thread()),
                0 => return Ok(msg.wParam.0 as i32),
                _ => {
                    // SAFETY: standard dispatch of a message retrieved above.
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
    }
}

/// Default handler for messages the app does not care about.
pub fn default_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: forwarding the exact arguments received by the window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Show a simple informational message box owned by no window.
pub fn message_box(title: &str, text: &str) {
    let title = to_wide(OsStr::new(title));
    let text = to_wide(OsStr::new(text));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

/// The broadcast message Explorer sends after (re)starting.
///
/// Cached because the id is stable for the process lifetime and this is compared
/// against every dispatched message.
pub fn taskbar_created_message() -> u32 {
    *TASKBAR_CREATED.get_or_init(|| {
        // SAFETY: registering a message name; no pointers leave the call.
        unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
    })
}

/// Client dimensions and scale for one synchronous WM_PAINT callback.
pub struct FramePaint {
    pub dc: windows::Win32::Graphics::Gdi::HDC,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

/// Messages shared by the two framed windows.
pub enum FrameEvent {
    Paint(FramePaint),
    Click { x: f32, y: f32 },
    Key { key: u32, ctrl: bool },
    AppearanceChanged,
    Moved,
    Closed,
}

/// Frame callbacks run on the creating thread. Keep Win32 pointer handling here.
pub trait FrameHandler {
    const MIN_SIZE: (i32, i32);
    fn on_event(hwnd: HWND, event: FrameEvent);
}

#[derive(Debug, Clone, Copy)]
pub struct FrameOptions {
    /// Preferred client dimensions in physical pixels.
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    /// Remembered outer rectangle (x, y, width, height) in physical pixels.
    pub bounds: Option<(i32, i32, i32, i32)>,
}

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromRect, PAINTSTRUCT,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HWND_TOP, IsIconic, IsZoomed, MINMAXINFO, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
    ShowWindow, WM_DESTROY, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND,
    WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONUP, WM_PAINT, WM_SIZE,
    WS_OVERLAPPEDWINDOW,
};

/// Physical work area of the monitor containing most of this rectangle.
pub fn work_area(anchor: RECT) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: anchor and the correctly sized output buffer are local to the call.
    unsafe {
        let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info.rcWork)
    }
}

fn fit_bounds(mut rect: RECT, work: RECT) -> RECT {
    let width = (rect.right - rect.left).min(work.right - work.left);
    let height = (rect.bottom - rect.top).min(work.bottom - work.top);
    rect.left = rect.left.clamp(work.left, work.right - width);
    rect.top = rect.top.clamp(work.top, work.bottom - height);
    rect.right = rect.left + width;
    rect.bottom = rect.top + height;
    rect
}

fn initial_rect(options: FrameOptions) -> RECT {
    let mut rect = if let Some((x, y, width, height)) = options.bounds {
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    } else {
        let mut client = RECT {
            right: options.width,
            bottom: options.height,
            ..Default::default()
        };
        // SAFETY: the in/out RECT describes our desired client size and the
        // style, menu and DPI arguments correspond to the new frame.
        unsafe {
            let _ = AdjustWindowRectExForDpi(
                &mut client,
                WS_OVERLAPPEDWINDOW,
                false,
                WINDOW_EX_STYLE(0),
                options.dpi,
            );
        }
        client
    };
    let anchor = if options.bounds.is_some() {
        rect
    } else {
        RECT::default()
    };
    if let Some(work) = work_area(anchor) {
        if options.bounds.is_none() {
            let x = (work.left + work.right - rect.left - rect.right) / 2;
            let y = (work.top + work.bottom - rect.top - rect.bottom) / 2;
            rect.left += x;
            rect.right += x;
            rect.top += y;
            rect.bottom += y;
        }
        rect = fit_bounds(rect, work);
    }
    rect
}

/// Create a hidden framed window. Install its content before calling show_frame.
pub fn create_frame_window<T: FrameHandler>(
    class_name: &str,
    title: &str,
    options: FrameOptions,
) -> Result<HWND> {
    let class_wide = to_wide(OsStr::new(class_name));
    // SAFETY: the null module name selects our own executable.
    let instance = unsafe { GetModuleHandleW(None)? };

    // Our DIB covers the whole client. A class brush would flash while resizing
    // and allocating a new one on every attempted registration would leak it.
    let class = WNDCLASSW {
        lpfnWndProc: Some(frame_proc::<T>),
        hCursor: arrow_cursor(),
        hInstance: instance.into(),
        lpszClassName: PCWSTR(class_wide.as_ptr()),
        hIcon: crate::tray::app_icon().unwrap_or_default(),
        ..Default::default()
    };
    // SAFETY: class and its name outlive registration. Reopening reuses the class.
    unsafe {
        let _ = RegisterClassW(&class);
    }

    let title_wide = to_wide(OsStr::new(title));
    let rect = initial_rect(options);
    // SAFETY: both strings are NUL-terminated and live for the call.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

pub fn show_frame(hwnd: HWND) {
    // SAFETY: the initialized frame belongs to this thread. These flags
    // preserve its position, dimensions and maximized state.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        // An autostart launcher can specify SW_HIDE for the first ShowWindow.
        // A user-requested frame must still be made visible.
        if let Err(error) = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        ) {
            log::warn!("could not raise frame: {error}");
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn invalidate(hwnd: HWND) {
    // SAFETY: no rectangle means the entire client area. No background erase.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn minimized(hwnd: HWND) -> bool {
    // SAFETY: IsIconic is a read-only query on the frame's window handle.
    unsafe { IsIconic(hwnd).as_bool() }
}

/// Only persist the normal frame, never an iconic or maximized rectangle.
pub fn normal_bounds(hwnd: HWND) -> Option<RECT> {
    // SAFETY: read-only state queries on a live window.
    if unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() } {
        return None;
    }
    Some(crate::strip_window::window_rect(hwnd))
}

unsafe extern "system" fn frame_proc<T: FrameHandler>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO if lparam.0 != 0 => {
            // SAFETY: this message supplies writable MINMAXINFO for this call.
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            // SAFETY: a query on the window being sized, no pointers involved.
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
            info.ptMinTrackSize.x = T::MIN_SIZE.0 * dpi / 96;
            info.ptMinTrackSize.y = T::MIN_SIZE.1 * dpi / 96;
            if let Some(work) = work_area(crate::strip_window::window_rect(hwnd)) {
                info.ptMinTrackSize.x = info.ptMinTrackSize.x.min(work.right - work.left);
                info.ptMinTrackSize.y = info.ptMinTrackSize.y.min(work.bottom - work.top);
            }
        }
        WM_DPICHANGED if lparam.0 != 0 => {
            // SAFETY: Windows supplies a suggested RECT for the duration of this message.
            let rect = unsafe { *(lparam.0 as *const RECT) };
            let rect = work_area(rect).map_or(rect, |work| fit_bounds(rect, work));
            // SAFETY: our window, no z-order or activation change.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            invalidate(hwnd);
        }
        WM_SIZE => invalidate(hwnd),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let mut rect = RECT::default();
            // SAFETY: ps is local to this handler and used for the matching EndPaint.
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            // SAFETY: valid output rectangle, both queries refer to the painting HWND.
            let scale = unsafe {
                let _ = GetClientRect(hwnd, &mut rect);
                GetDpiForWindow(hwnd).max(96) as f32 / 96.0
            };
            if rect.right > 0 && rect.bottom > 0 && !dc.is_invalid() {
                T::on_event(
                    hwnd,
                    FrameEvent::Paint(FramePaint {
                        dc,
                        width: rect.right as u32,
                        height: rect.bottom as u32,
                        scale,
                    }),
                );
            }
            // SAFETY: same hwnd and paint structure used for BeginPaint above.
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
        }
        WM_LBUTTONUP => T::on_event(
            hwnd,
            FrameEvent::Click {
                x: lparam.0 as i16 as f32,
                y: (lparam.0 >> 16) as i16 as f32,
            },
        ),
        WM_KEYDOWN if wparam.0 == 0x1B => crate::destroy_window(hwnd),
        WM_KEYDOWN => {
            // SAFETY: synchronous key state for VK_CONTROL, no pointers.
            let ctrl =
                unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 };
            T::on_event(
                hwnd,
                FrameEvent::Key {
                    key: wparam.0 as u32,
                    ctrl,
                },
            );
        }
        WM_EXITSIZEMOVE => T::on_event(hwnd, FrameEvent::Moved),
        WM_DESTROY => T::on_event(hwnd, FrameEvent::Closed),
        WM_DWMCOMPOSITIONCHANGED => {
            T::on_event(hwnd, FrameEvent::AppearanceChanged);
            return default_proc(hwnd, msg, wparam, lparam);
        }
        _ => return default_proc(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

/// Enable translucent client rendering only when both DWM operations succeed.
/// Opaque client pixels otherwise cover the system material even when enabled.
pub fn apply_frame_style(hwnd: HWND, dark: bool, mica: bool) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
        DwmSetWindowAttribute,
    };
    use windows::Win32::UI::Controls::MARGINS;

    let attribute = |key, value: i32| {
        // SAFETY: the three DWM attributes below expect a BOOL or a 32-bit enum.
        // DWM copies the value synchronously.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                key,
                (&value as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        }
    };
    let _ = attribute(DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark));
    let _ = attribute(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);

    if mica
        && crate::theme::transparency_enabled()
        && attribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW.0).is_ok()
    {
        let full = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        // SAFETY: a valid MARGINS with negative widths extends across the full client.
        if unsafe { DwmExtendFrameIntoClientArea(hwnd, &full) }.is_ok() {
            return true;
        }
    }

    // Reset both parts on a live toggle, including a partially successful enable.
    let _ = attribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE.0);
    // SAFETY: local zero margins restore the normal frame.
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default());
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_restores_arrow_when_pointer_leaves_resize_border() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetCursor, HTBOTTOM, HTCLIENT, IDC_SIZENS, SendMessageW, WM_MOUSEMOVE, WM_SETCURSOR,
        };

        struct Frame;
        impl FrameHandler for Frame {
            const MIN_SIZE: (i32, i32) = (100, 100);
            fn on_event(_: HWND, _: FrameEvent) {}
        }

        let hwnd = create_frame_window::<Frame>(
            "StatLineCursorTestFrame",
            "",
            FrameOptions {
                width: 300,
                height: 200,
                dpi: 96,
                bounds: None,
            },
        )
        .expect("hidden test frame");

        let hit = |region| {
            let data = LPARAM(((WM_MOUSEMOVE << 16) | region) as isize);
            // SAFETY: this sends the documented scalar cursor parameters to
            // our own hidden frame synchronously on its creating thread.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_SETCURSOR,
                    Some(WPARAM(hwnd.0 as usize)),
                    Some(data),
                );
                GetCursor()
            }
        };
        // SAFETY: both handles are shared Windows cursors on this thread.
        let (original, resize) = unsafe { (GetCursor(), LoadCursorW(None, IDC_SIZENS).unwrap()) };
        let border = hit(HTBOTTOM);
        let client = hit(HTCLIENT);
        // SAFETY: restore the cursor saved above on this same UI thread.
        unsafe { SetCursor(Some(original)) };
        crate::destroy_window(hwnd);
        assert_eq!(border, resize);
        assert_eq!(client, arrow_cursor());
        assert_ne!(client, border);
    }

    #[test]
    fn keeps_title_bar_inside_work_area_on_a_left_hand_monitor() {
        let work = RECT {
            left: -1600,
            top: 28,
            right: 0,
            bottom: 900,
        };
        let rect = RECT {
            left: -1900,
            top: -50,
            right: -900,
            bottom: 570,
        };
        let fit = fit_bounds(rect, work);
        assert_eq!(
            (fit.left, fit.top, fit.right, fit.bottom),
            (-1600, 28, -600, 648)
        );
    }

    #[test]
    fn fits_saved_large_window_after_a_monitor_change() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 720,
        };
        let rect = RECT {
            left: 1800,
            top: 0,
            right: 3600,
            bottom: 900,
        };
        assert_eq!(fit_bounds(rect, work), work);
    }
}
