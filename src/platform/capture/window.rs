//! Find a desktop window under the pointer without moving or activating it.
use super::monitor_info;
use windows::{
    core::{Error, Result, BOOL},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::*,
    },
};

pub const WINDOW_ENDED: &str = "撮影対象のウィンドウが閉じられたか、表示されなくなりました";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    // Keep the numeric HWND and revalidate its identity on the capture worker.
    handle: isize,
    thread: u32,
    process: u32,
}
impl Window {
    #[cfg(test)]
    pub(crate) fn fake(handle: isize) -> Self {
        Self {
            handle,
            thread: 1,
            process: 1,
        }
    }

    pub fn hwnd(self) -> HWND {
        HWND(self.handle as *mut _)
    }

    pub fn available(self) -> bool {
        unsafe {
            let h = self.hwnd();
            let mut process = 0;
            let thread = GetWindowThreadProcessId(h, Some(&mut process));
            if (thread, process) != (self.thread, self.process)
                || !IsWindowVisible(h).as_bool()
                || IsIconic(h).as_bool()
            {
                return false;
            }
            // Windows on another virtual desktop, among others, may be visible but cloaked.
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            );
            cloaked == 0
        }
    }

    pub fn work_area(self) -> Result<RECT> {
        if !self.available() {
            return Err(Error::new(E_FAIL, WINDOW_ENDED));
        }
        let handle = unsafe { MonitorFromWindow(self.hwnd(), MONITOR_DEFAULTTONEAREST) };
        Ok(monitor_info(handle)?.rcWork)
    }
}

/// Walk top-level windows in Z order: WindowFromPoint would hit our input overlay.
pub fn window_at(point: POINT) -> Result<Option<(Window, RECT)>> {
    struct Probe {
        point: POINT,
        own_process: u32,
        shell: HWND,
        covered: bool,
        hit: Option<(Window, RECT)>,
    }
    unsafe extern "system" fn probe(h: HWND, data: LPARAM) -> BOOL {
        let probe = &mut *(data.0 as *mut Probe);
        let mut process = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut process));
        if thread == 0 || process == probe.own_process || h == probe.shell {
            return BOOL(1);
        }
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if style.contains(WS_EX_LAYERED | WS_EX_TRANSPARENT) {
            return BOOL(1);
        }
        let window = Window {
            handle: h.0 as isize,
            thread,
            process,
        };
        let mut rect = RECT::default();
        if GetWindowRect(h, &mut rect).is_err()
            || !PtInRect(&rect, probe.point).as_bool()
            || !window.available()
        {
            return BOOL(1);
        }
        // The DWM frame excludes invisible resize margins. Fall back to the window rect.
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut frame as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            frame = rect;
        }
        if !PtInRect(&frame, probe.point).as_bool() || !inside_region(h, rect, probe.point) {
            return BOOL(1);
        }

        // A visible taskbar, menu, or other ineligible surface must not select a window behind it.
        probe.covered = true;
        if !style.contains(WS_EX_TOOLWINDOW) {
            let mut title = [0u16; 256];
            let len = GetWindowTextW(h, &mut title) as usize;
            if !String::from_utf16_lossy(&title[..len]).trim().is_empty() {
                probe.hit = Some((window, frame));
            }
        }
        BOOL(0)
    }
    unsafe {
        let mut state = Probe {
            point,
            own_process: GetCurrentProcessId(),
            shell: GetShellWindow(),
            covered: false,
            hit: None,
        };
        let result = EnumWindows(Some(probe), LPARAM(&mut state as *mut _ as isize));
        if !state.covered {
            result?;
        }
        Ok(state.hit)
    }
}

unsafe fn inside_region(h: HWND, rect: RECT, point: POINT) -> bool {
    let region = CreateRectRgn(0, 0, 0, 0);
    // No explicit window region is the common case. Coordinates are relative to the window.
    let inside = region.is_invalid()
        || GetWindowRgn(h, region).0 == ERROR
        || PtInRegion(region, point.x - rect.left, point.y - rect.top).as_bool();
    if !region.is_invalid() {
        let _ = DeleteObject(region.into());
    }
    inside
}
