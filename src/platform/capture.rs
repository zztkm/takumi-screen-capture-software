pub(super) mod graphics;
mod window;

pub use graphics::grab_window;
pub use window::{windows_for_capture, Window};

use crate::pixels::{Pixels, Region};
use tscs::drag::CaptureRegion;
use windows::{
    core::{Error, Result, BOOL},
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::GetCursorPos},
};

pub const DISPLAY_CHANGED: &str = "撮影対象のモニターが変更または切断されました";

#[derive(Clone, Copy)]
pub enum Target {
    Screen(ScreenArea),
    Window(Window),
}

#[derive(Clone, Copy)]
pub struct ScreenArea {
    bounds: RECT,
    region: Region,
}
impl ScreenArea {
    pub fn rectangle(bounds: RECT, committed: CaptureRegion) -> Self {
        Self {
            bounds,
            region: committed.into_region(),
        }
    }

    pub fn fullscreen(bounds: RECT) -> Result<Self> {
        let (w, h) = dimensions(bounds)?;
        Ok(Self {
            bounds,
            region: Region { x: 0, y: 0, w, h },
        })
    }

    fn monitor(self) -> Result<HMONITOR> {
        unsafe {
            let handle = MonitorFromRect(&self.bounds, MONITOR_DEFAULTTONULL);
            if monitor_info(handle)?.rcMonitor != self.bounds {
                return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
            }
            Ok(handle)
        }
    }
}

pub fn dimensions(bounds: RECT) -> Result<(u32, u32)> {
    let (w, h) = (
        bounds.right.checked_sub(bounds.left),
        bounds.bottom.checked_sub(bounds.top),
    );
    w.zip(h)
        .filter(|&(w, h)| w > 0 && h > 0)
        .map(|(w, h)| (w as u32, h as u32))
        .ok_or_else(|| Error::new(E_INVALIDARG, "撮影範囲が対応範囲外です"))
}

fn monitor_info(handle: HMONITOR) -> Result<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if handle.is_invalid() || !unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
        return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
    }
    Ok(info)
}

pub fn monitors() -> Result<Vec<MONITORINFO>> {
    unsafe extern "system" fn collect(
        handle: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<MONITORINFO>);
        if let Ok(info) = monitor_info(handle) {
            list.push(info);
        }
        BOOL(1)
    }
    let mut list = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut list as *mut _ as isize),
        )
        .ok()?;
    }
    if list.is_empty() {
        return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
    }
    // Use desktop order, not Windows' enumeration order. These are not Settings display IDs.
    list.sort_by_key(|info: &MONITORINFO| (info.rcMonitor.left, info.rcMonitor.top));
    Ok(list)
}
// Only called for validated Pixels dimensions (nonzero, at most 128 MiB).
fn bitmap_info(w: u32, h: u32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Query geometry only. No screen pixels are read while starting a drag.
pub unsafe fn monitor_at_cursor() -> Result<(RECT, RECT)> {
    let mut pos = POINT::default();
    GetCursorPos(&mut pos)?;
    let mon = monitor_info(MonitorFromPoint(pos, MONITOR_DEFAULTTONEAREST))?;
    Ok((mon.rcMonitor, mon.rcWork))
}

/// Read just the requested desktop pixels, after any selection UI has been hidden.
pub unsafe fn grab(area: ScreenArea) -> Result<Pixels> {
    area.monitor()?;
    let ScreenArea { bounds, region: r } = area;
    let (w, h) = (r.w, r.h);
    let len = Pixels::len_for(w, h)?;
    let offset = |origin: i32, local: u32| {
        i32::try_from(i64::from(origin) + i64::from(local))
            .map_err(|_| Error::new(E_INVALIDARG, "撮影位置が対応範囲外です"))
    };
    let x = offset(bounds.left, r.x)?;
    let y = offset(bounds.top, r.y)?;
    let screen = GetDC(None);
    if screen.is_invalid() {
        return Err(Error::from_thread());
    }
    let dc = CreateCompatibleDC(Some(screen));
    let result = (|| {
        if dc.is_invalid() {
            return Err(Error::from_thread());
        }
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(
            Some(dc),
            &bitmap_info(w, h),
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )?;
        let old = SelectObject(dc, bmp.into());
        let result = if old.is_invalid() || bits.is_null() {
            Err(Error::from_thread())
        } else {
            BitBlt(
                dc,
                0,
                0,
                w as i32,
                h as i32,
                Some(screen),
                x,
                y,
                SRCCOPY | CAPTUREBLT,
            )
            .and_then(|()| {
                GdiFlush().ok()?;
                Pixels::new(
                    w,
                    h,
                    std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec(),
                )
                .map_err(Into::into)
            })
        };
        if !old.is_invalid() {
            SelectObject(dc, old);
        }
        let _ = DeleteObject(bmp.into());
        result
    })();
    if !dc.is_invalid() {
        let _ = DeleteDC(dc);
    }
    ReleaseDC(None, screen);
    result
}
pub unsafe fn blit(dc: HDC, img: &Pixels, r: RECT) {
    let (w, h) = img.size();
    StretchDIBits(
        dc,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        0,
        0,
        w as i32,
        h as i32,
        Some(img.bytes().as_ptr().cast()),
        &bitmap_info(w, h),
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_uses_the_entire_monitor_in_local_coordinates() {
        let bounds = RECT {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880,
        };
        let area = ScreenArea::fullscreen(bounds).unwrap();
        assert_eq!(area.bounds, bounds);
        assert_eq!(
            area.region,
            Region {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080
            }
        );
        assert!(ScreenArea::fullscreen(RECT::default()).is_err());
    }

    #[test]
    fn capture_requests_top_down_opaque_bgra() {
        let header = bitmap_info(17, 31).bmiHeader;
        assert_eq!(header.biSize, 40);
        assert_eq!((header.biWidth, header.biHeight), (17, -31));
        assert_eq!((header.biPlanes, header.biBitCount), (1, 32));
        assert_eq!(header.biCompression, BI_RGB.0);
    }
}
