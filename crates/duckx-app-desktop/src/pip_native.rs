//! Native window helpers for floating Picture-in-Picture (PIP) windows.
//!
//! The workspace denies `unsafe_code`. All Win32 API calls live inside the
//! `#[allow(unsafe_code)]` submodule below, while non-Windows targets use safe
//! GPUI fallbacks.

use gpui::{Bounds, ForegroundExecutor, Pixels, Point, Size, Window};

/// Ensures the PIP window stays topmost without stealing focus or inheriting
/// rounded DWM window corners.
pub(crate) fn make_window_topmost(window: &Window) {
    #[cfg(windows)]
    windows::make_window_topmost(window);
    #[cfg(not(windows))]
    let _ = window;
}

/// Schedules moving the PIP window to `origin` (logical pixels) on the
/// foreground executor so `WM_MOVE` never re-enters an active GPUI `Window` borrow.
pub(crate) fn set_window_origin_topmost(
    window: &Window,
    origin: Point<Pixels>,
    executor: &ForegroundExecutor,
) {
    #[cfg(windows)]
    windows::set_window_origin_topmost(window, origin, executor);
    #[cfg(not(windows))]
    {
        let _ = (window, origin, executor);
    }
}

/// Schedules atomically moving and resizing the PIP window to `(origin, size)`
/// in logical pixels on the foreground executor so `WM_SIZE` / `WM_MOVE` run
/// after the current GPUI `Window` borrow ends, keeping `viewport_size` in sync.
pub(crate) fn set_window_bounds_topmost(
    window: &mut Window,
    origin: Point<Pixels>,
    size: Size<Pixels>,
    executor: &ForegroundExecutor,
) {
    #[cfg(windows)]
    windows::set_window_bounds_topmost(window, origin, size, executor);
    #[cfg(not(windows))]
    {
        let _ = (origin, executor);
        window.resize(size);
    }
}

/// Toggles true cross-application click-through (`WS_EX_TRANSPARENT` +
/// idempotent `WM_NCHITTEST -> HTTRANSPARENT` subclass).
pub(crate) fn set_window_clickthrough(window: &Window, enabled: bool) {
    #[cfg(windows)]
    windows::set_window_clickthrough(window, enabled);
    #[cfg(not(windows))]
    let _ = (window, enabled);
}

/// Current outer window bounds in logical pixels.
///
/// Reads live OS coordinates on Windows so rapid drags and resizes do not drift
/// from cached GPUI window state.
pub(crate) fn window_bounds_logical(window: &Window) -> Bounds<Pixels> {
    #[cfg(windows)]
    {
        windows::window_bounds_logical(window).unwrap_or_else(|| window.bounds())
    }
    #[cfg(not(windows))]
    {
        window.bounds()
    }
}

/// Current cursor position in virtual-screen logical pixels matching `window.scale_factor()`.
pub(crate) fn cursor_screen_logical(window: &Window) -> Point<Pixels> {
    #[cfg(windows)]
    {
        windows::cursor_screen_logical(window).unwrap_or_else(|| window.bounds().origin)
    }
    #[cfg(not(windows))]
    {
        window.bounds().origin
    }
}

/// Maximum virtual-screen window size in logical pixels for `scale`.
///
/// Bounding PiP windows within this size prevents Windows `ptMaxTrackSize`
/// from clamping one axis independently and distorting the image aspect ratio.
pub(crate) fn max_window_size_logical(scale: f32) -> Option<Size<Pixels>> {
    #[cfg(windows)]
    {
        windows::max_window_size_logical(scale)
    }
    #[cfg(not(windows))]
    {
        let _ = scale;
        None
    }
}

/// Clamps a PIP window origin so at least `48px` of the window remains visible
/// on the virtual desktop (e.g. if a previously used monitor was unplugged).
pub(crate) fn clamp_origin_to_virtual_screen(
    origin: Point<Pixels>,
    size: Size<Pixels>,
    scale: f32,
) -> Point<Pixels> {
    #[cfg(windows)]
    {
        windows::clamp_origin_to_virtual_screen(origin, size, scale)
    }
    #[cfg(not(windows))]
    {
        let _ = (size, scale);
        origin
    }
}

/// Captures mouse input to `window` during drag-move/resize operations.
pub(crate) fn capture_window_mouse(window: &Window) {
    #[cfg(windows)]
    windows::capture_window_mouse(window);
    #[cfg(not(windows))]
    let _ = window;
}

/// Releases mouse capture started by [`capture_window_mouse`].
pub(crate) fn release_window_mouse() {
    #[cfg(windows)]
    windows::release_window_mouse();
}

/// Returns `true` while the primary mouse button is physically depressed.
pub(crate) fn is_left_mouse_down() -> bool {
    #[cfg(windows)]
    {
        windows::is_left_mouse_down()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use gpui::{Bounds, ForegroundExecutor, Pixels, Point, Size, Window, point, px, size};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, SetCapture, VK_LBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, GWL_EXSTYLE, GWLP_WNDPROC, GetCursorPos, GetPropW, GetSystemMetrics,
        GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IsWindow, LWA_ALPHA, RemovePropW,
        SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
        SetLayeredWindowAttributes, SetPropW, SetWindowLongPtrW, SetWindowPos, WM_NCHITTEST,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TRANSPARENT,
    };

    const PIP_PROP_NAME: &[u16] = &[68, 85, 67, 75, 88, 80, 73, 80, 0]; // "DUCKXPIP\0"
    const HTTRANSPARENT: isize = -1;
    const MIN_VISIBLE_PX: f32 = 48.0;

    fn hwnd_of(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get() as HWND)
    }

    fn apply_dwm_frameless_prefs(hwnd: HWND) {
        let corner_preference = DWMWCP_DONOTROUND;
        let nonclient_policy = DWMNCRP_DISABLED;
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &corner_preference as *const _ as _,
                std::mem::size_of_val(&corner_preference) as u32,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY as u32,
                &nonclient_policy as *const _ as _,
                std::mem::size_of_val(&nonclient_policy) as u32,
            );
        }
    }

    pub(super) fn make_window_topmost(window: &Window) {
        let Some(hwnd) = hwnd_of(window) else {
            return;
        };
        apply_dwm_frameless_prefs(hwnd);
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub(super) fn set_window_origin_topmost(
        window: &Window,
        origin: Point<Pixels>,
        executor: &ForegroundExecutor,
    ) {
        let Some(hwnd) = hwnd_of(window) else {
            return;
        };
        let hwnd_raw = hwnd as usize;
        let scale = window.scale_factor().max(0.01);
        let x = (origin.x.as_f32() * scale).round() as i32;
        let y = (origin.y.as_f32() * scale).round() as i32;
        executor
            .spawn(async move {
                let hwnd = hwnd_raw as HWND;
                unsafe {
                    if IsWindow(hwnd) == 0 {
                        return;
                    }
                    apply_dwm_frameless_prefs(hwnd);
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            })
            .detach();
    }

    pub(super) fn set_window_bounds_topmost(
        window: &Window,
        origin: Point<Pixels>,
        next_size: Size<Pixels>,
        executor: &ForegroundExecutor,
    ) {
        let Some(hwnd) = hwnd_of(window) else {
            return;
        };
        let hwnd_raw = hwnd as usize;
        let scale = window.scale_factor().max(0.01);
        let x = (origin.x.as_f32() * scale).round() as i32;
        let y = (origin.y.as_f32() * scale).round() as i32;
        let w = (next_size.width.as_f32() * scale).round().max(1.0) as i32;
        let h = (next_size.height.as_f32() * scale).round().max(1.0) as i32;
        executor
            .spawn(async move {
                let hwnd = hwnd_raw as HWND;
                unsafe {
                    if IsWindow(hwnd) == 0 {
                        return;
                    }
                    apply_dwm_frameless_prefs(hwnd);
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            })
            .detach();
    }

    unsafe extern "system" fn pip_subproc(
        hwnd: HWND,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == WM_NCHITTEST {
            return HTTRANSPARENT;
        }
        let orig = unsafe { GetPropW(hwnd, PIP_PROP_NAME.as_ptr()) };
        if !orig.is_null() {
            let proc_fn = unsafe {
                std::mem::transmute::<
                    *mut core::ffi::c_void,
                    unsafe extern "system" fn(HWND, u32, usize, isize) -> isize,
                >(orig)
            };
            unsafe { CallWindowProcW(Some(proc_fn), hwnd, msg, wparam, lparam) }
        } else {
            0
        }
    }

    pub(super) fn set_window_clickthrough(window: &Window, enabled: bool) {
        let Some(hwnd) = hwnd_of(window) else {
            return;
        };
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let clickthrough_bits = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
            if enabled {
                if (ex_style & clickthrough_bits) != clickthrough_bits {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | clickthrough_bits);
                }
                if (ex_style & (WS_EX_NOREDIRECTIONBITMAP as isize)) == 0 {
                    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                }
                // Idempotent guard: never replace GWLP_WNDPROC twice, which would
                // otherwise save pip_subproc as `orig` and infinitely recurse.
                if GetPropW(hwnd, PIP_PROP_NAME.as_ptr()).is_null() {
                    let orig =
                        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, pip_subproc as *const () as isize);
                    if orig != 0 {
                        SetPropW(hwnd, PIP_PROP_NAME.as_ptr(), orig as *mut core::ffi::c_void);
                    }
                }
            } else {
                if (ex_style & clickthrough_bits) != 0 {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !clickthrough_bits);
                }
                let orig = GetPropW(hwnd, PIP_PROP_NAME.as_ptr());
                if !orig.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig as isize);
                    RemovePropW(hwnd, PIP_PROP_NAME.as_ptr());
                }
            }
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
        }
    }

    pub(super) fn window_bounds_logical(window: &Window) -> Option<Bounds<Pixels>> {
        let hwnd = hwnd_of(window)?;
        let scale = window.scale_factor().max(0.01);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return None;
            }
        }
        Some(Bounds {
            origin: point(px(rect.left as f32 / scale), px(rect.top as f32 / scale)),
            size: size(
                px((rect.right - rect.left).max(1) as f32 / scale),
                px((rect.bottom - rect.top).max(1) as f32 / scale),
            ),
        })
    }

    pub(super) fn cursor_screen_logical(window: &Window) -> Option<Point<Pixels>> {
        let mut cursor = POINT { x: 0, y: 0 };
        let scale = window.scale_factor().max(0.01);
        unsafe {
            if GetCursorPos(&mut cursor) == 0 {
                return None;
            }
        }
        Some(point(
            px(cursor.x as f32 / scale),
            px(cursor.y as f32 / scale),
        ))
    }

    pub(super) fn max_window_size_logical(scale: f32) -> Option<Size<Pixels>> {
        let scale = scale.max(0.01);
        let (vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if vw <= 0 || vh <= 0 {
            return None;
        }
        Some(size(
            px((vw as f32 / scale).floor().max(1.0)),
            px((vh as f32 / scale).floor().max(1.0)),
        ))
    }

    pub(super) fn clamp_origin_to_virtual_screen(
        origin: Point<Pixels>,
        win_size: Size<Pixels>,
        scale: f32,
    ) -> Point<Pixels> {
        let scale = scale.max(0.01);
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if vw <= 0 || vh <= 0 {
            return origin;
        }
        let min_x = vx as f32 / scale;
        let min_y = vy as f32 / scale;
        let max_x = (vx + vw) as f32 / scale;
        let max_y = (vy + vh) as f32 / scale;
        let w = win_size.width.as_f32().max(1.0);
        let h = win_size.height.as_f32().max(1.0);
        let keep_w = w.min(MIN_VISIBLE_PX);
        let keep_h = h.min(MIN_VISIBLE_PX);
        let clamped_x = origin.x.as_f32().clamp(min_x - w + keep_w, max_x - keep_w);
        let clamped_y = origin.y.as_f32().clamp(min_y - h + keep_h, max_y - keep_h);
        point(px(clamped_x), px(clamped_y))
    }

    pub(super) fn capture_window_mouse(window: &Window) {
        let Some(hwnd) = hwnd_of(window) else {
            return;
        };
        unsafe {
            SetCapture(hwnd);
        }
    }

    pub(super) fn release_window_mouse() {
        unsafe {
            ReleaseCapture();
        }
    }

    pub(super) fn is_left_mouse_down() -> bool {
        unsafe { GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000 != 0 }
    }
}
