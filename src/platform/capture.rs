use crate::pixels::Pixels;
use windows::{
    core::{Error, Result},
    Win32::{Foundation::*, Graphics::Gdi::*},
};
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

/// The monitor and all GDI resources are accessed only for an explicit capture request.
pub unsafe fn freeze() -> Result<(RECT, RECT, Pixels)> {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pos = POINT::default();
    GetCursorPos(&mut pos)?;
    let mut mon = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(MonitorFromPoint(pos, MONITOR_DEFAULTTONEAREST), &mut mon).ok()?;
    let r = mon.rcMonitor;
    let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
    let len = Pixels::len_for(w, h)?;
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
                r.left,
                r.top,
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
    Ok((r, mon.rcWork, result?))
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
    fn capture_requests_top_down_opaque_bgra() {
        let header = bitmap_info(17, 31).bmiHeader;
        assert_eq!(header.biSize, 40);
        assert_eq!((header.biWidth, header.biHeight), (17, -31));
        assert_eq!((header.biPlanes, header.biBitCount), (1, 32));
        assert_eq!(header.biCompression, BI_RGB.0);
    }
}
