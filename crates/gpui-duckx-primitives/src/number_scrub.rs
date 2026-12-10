//! Horizontal number scrubbing: pixel deltas, Shift/Ctrl multipliers, and a
//! Windows pointer lock that keeps the cursor on the field while the value
//! keeps changing past the screen edge.

use gpui::{Bounds, Pixels, Window};

/// Logical pixels of pointer travel that equal one `step` at scrub speed `1`.
pub(crate) const SCRUB_PIXELS_PER_STEP: f32 = 6.0;

/// Shift scrubs quickly, Ctrl or Cmd scrubs finely, and holding both cancels out.
pub(crate) fn scrub_multiplier(shift: bool, fine: bool) -> f32 {
    match (shift, fine) {
        (true, false) => 10.0,
        (false, true) => 0.1,
        _ => 1.0,
    }
}

/// Value change for `dx` logical pixels of real pointer travel.
pub(crate) fn scrub_delta(dx: f32, step: f32, speed: f32, multiplier: f32) -> f32 {
    (dx / SCRUB_PIXELS_PER_STEP) * step * speed * multiplier
}

/// Hides the cursor, confines it to `field`, and warps it inside that rect so
/// later [`sample_dx`] calls keep reporting movement after the screen edge.
///
/// Returns `false` when this platform cannot lock the pointer. The caller then
/// tracks ordinary window coordinates, which stop at the screen edge.
pub(crate) fn begin(window: &Window, field: Bounds<Pixels>) -> bool {
    #[cfg(windows)]
    {
        windows::begin(window, field)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, field);
        false
    }
}

/// Logical horizontal pixels moved since the previous sample.
///
/// `None` when no lock is active, the sample is the cursor warp itself, or the
/// button is no longer down (the lock is released in that last case).
pub(crate) fn sample_dx() -> Option<f32> {
    #[cfg(windows)]
    {
        windows::sample_dx()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Restores the cursor to where the scrub started and releases the clip.
pub(crate) fn end() {
    #[cfg(windows)]
    windows::end();
}

/// `true` when a cursor warp should be applied after this mouse callback returns.
pub(crate) fn warp_ready() -> bool {
    #[cfg(windows)]
    {
        windows::warp_ready()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Moves the cursor back inside the field. Call this outside the mouse callback.
pub(crate) fn flush_warp() {
    #[cfg(windows)]
    windows::flush_warp();
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::cell::{Cell, RefCell};

    use gpui::{Bounds, Pixels, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, ClipCursor, GWLP_WNDPROC, GetClipCursor, GetCursorPos, GetWindowLongPtrW,
        IsWindow, SetCursor, SetCursorPos, SetWindowLongPtrW, WA_INACTIVE, WM_ACTIVATE,
        WM_CANCELMODE, WM_DESTROY, WM_KILLFOCUS, WM_LBUTTONUP, WM_SETCURSOR,
    };

    struct Session {
        hwnd: HWND,
        prev: isize,
        origin: POINT,
        center_x: i32,
        clip: RECT,
        saved_clip: RECT,
        last_x: i32,
        scale: f32,
        ignore: bool,
        pending_warp: Option<(i32, i32)>,
        flush_queued: bool,
    }

    thread_local! {
        static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
        static INSTALLING: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn begin(window: &Window, field: Bounds<Pixels>) -> bool {
        if INSTALLING.with(Cell::get) {
            return SESSION.with(|slot| slot.borrow().is_some());
        }
        if SESSION.with(|slot| slot.borrow().is_some()) {
            end();
        }
        INSTALLING.with(|cell| cell.set(true));
        let installed = install(window, field);
        INSTALLING.with(|cell| cell.set(false));
        installed
    }

    fn install(window: &Window, field: Bounds<Pixels>) -> bool {
        let Some(hwnd) = hwnd_of(window) else {
            return false;
        };
        let Some(origin) = cursor_pos() else {
            return false;
        };
        let scale = window.scale_factor().max(0.01);
        let Some(clip) = field_clip(hwnd, field, scale, origin) else {
            return false;
        };
        let mut saved_clip = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            if GetClipCursor(&mut saved_clip) == 0 {
                return false;
            }
            let prev = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
            if prev == 0 || prev == number_scrub_wndproc as *const () as isize {
                return false;
            }
            // Publish the session before any call that can dispatch a nested message.
            SESSION.with(|slot| {
                *slot.borrow_mut() = Some(Session {
                    hwnd,
                    prev,
                    origin,
                    center_x: clip.left + (clip.right - clip.left) / 2,
                    clip,
                    saved_clip,
                    last_x: origin.x,
                    scale,
                    ignore: false,
                    pending_warp: None,
                    flush_queued: false,
                });
            });
            if SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                number_scrub_wndproc as *const () as isize,
            ) == 0
            {
                SESSION.with(|slot| slot.borrow_mut().take());
                return false;
            }
            if ClipCursor(&clip) == 0 {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, prev);
                SESSION.with(|slot| slot.borrow_mut().take());
                return false;
            }
            SetCursor(std::ptr::null_mut());
        }
        true
    }

    pub(super) fn sample_dx() -> Option<f32> {
        let alive = SESSION.with(|slot| slot.borrow().is_some());
        if !alive {
            return None;
        }
        if !left_button_down() {
            end();
            return None;
        }

        let sampled = SESSION.with(|slot| {
            let mut guard = slot.borrow_mut();
            let session = guard.as_mut()?;
            if session.ignore {
                session.ignore = false;
                if let Some(pos) = cursor_pos() {
                    session.last_x = pos.x;
                }
                return Some(None);
            }
            let pos = cursor_pos()?;
            let dx = pos.x.wrapping_sub(session.last_x);
            session.last_x = pos.x;
            let logical = dx as f32 / session.scale;
            if pos.x <= session.clip.left + 1 || pos.x >= session.clip.right - 2 {
                session.ignore = true;
                let y = pos.y.clamp(session.clip.top, session.clip.bottom - 1);
                session.last_x = session.center_x;
                session.pending_warp = Some((session.center_x, y));
            }
            Some(Some(logical))
        });

        sampled?
    }

    /// `true` once per queued cursor warp. The caller must apply it after the
    /// current mouse callback returns, so `SetCursorPos` cannot re-enter GPUI.
    pub(super) fn warp_ready() -> bool {
        SESSION.with(|slot| {
            let mut guard = slot.borrow_mut();
            let Some(session) = guard.as_mut() else {
                return false;
            };
            if session.pending_warp.is_some() && !session.flush_queued {
                session.flush_queued = true;
                true
            } else {
                false
            }
        })
    }

    pub(super) fn flush_warp() {
        let point = SESSION.with(|slot| {
            let mut guard = slot.borrow_mut();
            let Some(session) = guard.as_mut() else {
                return None;
            };
            session.flush_queued = false;
            session.pending_warp.take()
        });
        if let Some((x, y)) = point {
            unsafe {
                SetCursorPos(x, y);
            }
        }
    }

    pub(super) fn end() {
        let Some(session) = SESSION.with(|slot| slot.borrow_mut().take()) else {
            return;
        };
        unsafe {
            if IsWindow(session.hwnd) != 0 {
                SetWindowLongPtrW(session.hwnd, GWLP_WNDPROC, session.prev);
            }
            ClipCursor(&session.saved_clip);
            SetCursorPos(session.origin.x, session.origin.y);
        }
    }

    unsafe extern "system" fn number_scrub_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let prev = SESSION.with(|slot| slot.borrow().as_ref().map(|session| session.prev));
        let ours = SESSION.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|session| session.hwnd == hwnd)
        });
        if ours && msg == WM_SETCURSOR {
            unsafe {
                SetCursor(std::ptr::null_mut());
            }
            return 1;
        }
        // Deliver the button-up (or focus loss) before moving the cursor, so
        // GPUI finishes the drag at the release point and the following
        // `SetCursorPos` parks both the cursor and the hover on the field.
        let result = match prev {
            Some(prev) => unsafe { call_prev(prev, hwnd, msg, wparam, lparam) },
            None => 0,
        };
        if ours && ends_scrub(msg, wparam) {
            end();
        }
        result
    }

    fn ends_scrub(msg: u32, wparam: WPARAM) -> bool {
        match msg {
            WM_LBUTTONUP | WM_KILLFOCUS | WM_CANCELMODE | WM_DESTROY => true,
            WM_ACTIVATE => (wparam & 0xFFFF) as u32 == WA_INACTIVE,
            _ => false,
        }
    }

    unsafe fn call_prev(
        prev: isize,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let proc_fn = unsafe {
            std::mem::transmute::<
                isize,
                unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            >(prev)
        };
        unsafe { CallWindowProcW(Some(proc_fn), hwnd, msg, wparam, lparam) }
    }

    fn hwnd_of(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get() as HWND)
    }

    fn cursor_pos() -> Option<POINT> {
        unsafe {
            let mut pos = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pos) == 0 {
                None
            } else {
                Some(pos)
            }
        }
    }

    fn left_button_down() -> bool {
        unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) as u16 & 0x8000 != 0 }
    }

    fn field_clip(hwnd: HWND, field: Bounds<Pixels>, scale: f32, cursor: POINT) -> Option<RECT> {
        let mut top_left = physical_client(field.left().as_f32(), field.top().as_f32(), scale);
        let mut bottom_right =
            physical_client(field.right().as_f32(), field.bottom().as_f32(), scale);
        unsafe {
            if ClientToScreen(hwnd, &mut top_left) == 0
                || ClientToScreen(hwnd, &mut bottom_right) == 0
            {
                return None;
            }
        }
        let mut rect = RECT {
            left: top_left.x.min(bottom_right.x),
            top: top_left.y.min(bottom_right.y),
            right: top_left.x.max(bottom_right.x),
            bottom: top_left.y.max(bottom_right.y),
        };
        if rect.right - rect.left < 8 {
            rect.left = cursor.x - 24;
            rect.right = cursor.x + 24;
        }
        if rect.bottom - rect.top < 4 {
            rect.top = cursor.y - 8;
            rect.bottom = cursor.y + 8;
        }
        rect.left = rect.left.min(cursor.x);
        rect.right = rect.right.max(cursor.x + 1);
        rect.top = rect.top.min(cursor.y);
        rect.bottom = rect.bottom.max(cursor.y + 1);
        (rect.right > rect.left + 4 && rect.bottom > rect.top).then_some(rect)
    }

    fn physical_client(logical: f32, other: f32, scale: f32) -> POINT {
        POINT {
            x: (logical * scale).round() as i32,
            y: (other * scale).round() as i32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{scrub_delta, scrub_multiplier};

    #[test]
    fn shift_is_coarse_and_ctrl_is_fine() {
        assert_eq!(scrub_multiplier(false, false), 1.0);
        assert_eq!(scrub_multiplier(true, false), 10.0);
        assert_eq!(scrub_multiplier(false, true), 0.1);
        assert_eq!(scrub_multiplier(true, true), 1.0);
    }

    #[test]
    fn deltas_accumulate_from_travel_not_from_a_rescaled_offset() {
        let step = 1.0;
        let speed = 1.0;
        let mut raw = 10.0;
        raw += scrub_delta(6.0, step, speed, scrub_multiplier(false, false));
        assert_eq!(raw, 11.0);
        raw += scrub_delta(6.0, step, speed, scrub_multiplier(true, false));
        assert_eq!(raw, 21.0);
        raw += scrub_delta(6.0, step, speed, scrub_multiplier(false, true));
        assert!((raw - 21.1).abs() < 1e-4);
        raw += scrub_delta(12.0, step, speed, scrub_multiplier(true, true));
        assert!((raw - 23.1).abs() < 1e-4);
    }
}
