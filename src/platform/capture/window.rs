//! Enumerate real desktop windows without moving or activating them.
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

#[derive(Clone, Copy)]
pub struct Window {
    // Keep the numeric HWND and revalidate its identity on the capture worker.
    handle: isize,
    thread: u32,
    process: u32,
}
impl Window {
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

pub fn windows_for_capture() -> Result<Vec<(Window, String)>> {
    unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
        let windows = &mut *(data.0 as *mut Vec<(Window, String)>);
        let mut process = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut process));
        let window = Window {
            handle: h.0 as isize,
            thread,
            process,
        };
        if thread != 0
            && process != GetCurrentProcessId()
            && h != GetShellWindow()
            && GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize == 0
            && window.available()
        {
            let mut title = [0u16; 256];
            let len = GetWindowTextW(h, &mut title) as usize;
            let title = String::from_utf16_lossy(&title[..len]);
            if !title.trim().is_empty() {
                windows.push((window, title));
            }
        }
        BOOL(1)
    }
    let mut windows = Vec::new();
    unsafe {
        EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize))?;
    }
    Ok(windows)
}
