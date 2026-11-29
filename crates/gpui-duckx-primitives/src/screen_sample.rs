//! Sample the desktop pixel under the cursor (Windows), matching the legacy
//! screen eyedropper: `GetDC` / `GetPixel` plus `GetAsyncKeyState` for Enter and Esc.
//!
//! The workspace denies `unsafe_code`. The Win32 calls live in this module under
//! a narrower `allow`, and every other platform reports that sampling is unavailable.

/// `true` when this process can read a screen pixel under the cursor.
pub(crate) fn supported() -> bool {
    cfg!(windows)
}

/// RGB under the cursor, or `None` when sampling is unavailable or the pixel is invalid.
pub(crate) fn sample_under_cursor() -> Option<(u8, u8, u8)> {
    #[cfg(windows)]
    {
        windows::sample_under_cursor()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub(crate) fn confirm_held() -> bool {
    #[cfg(windows)]
    {
        windows::key_down(windows::VK_RETURN)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) fn cancel_held() -> bool {
    #[cfg(windows)]
    {
        windows::key_down(windows::VK_ESCAPE)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    pub(super) use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};

    pub(super) fn key_down(vk: u16) -> bool {
        unsafe { GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000 != 0 }
    }

    pub(super) fn sample_under_cursor() -> Option<(u8, u8, u8)> {
        unsafe {
            let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) == 0 {
                return None;
            }
            let hdc = GetDC(0 as HWND);
            if hdc.is_null() {
                return None;
            }
            let px = GetPixel(hdc, pt.x, pt.y);
            let _ = ReleaseDC(0 as HWND, hdc);
            // `CLR_INVALID`
            if px == 0xFFFF_FFFF {
                return None;
            }
            let r = (px & 0xFF) as u8;
            let g = ((px >> 8) & 0xFF) as u8;
            let b = ((px >> 16) & 0xFF) as u8;
            Some((r, g, b))
        }
    }
}
