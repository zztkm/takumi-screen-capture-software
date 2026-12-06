use capture_editor_look::pixels::Pixels;
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, Memory::*},
    },
};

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
            &Pixels::info(w, h),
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
        &Pixels::info(w, h),
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}
struct Global(Option<HGLOBAL>);
impl Drop for Global {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            unsafe {
                let _ = GlobalFree(Some(h));
            }
        }
    }
}
struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
unsafe fn prepare_dib(img: &Pixels) -> Result<Global> {
    let bytes = img.dib();
    let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
    let block = Global(Some(handle));
    let dest = GlobalLock(handle);
    if dest.is_null() {
        return Err(Error::from_thread());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest.cast(), bytes.len());
    SetLastError(ERROR_SUCCESS);
    if GlobalUnlock(handle).is_err() && GetLastError() != ERROR_SUCCESS {
        return Err(Error::from_thread());
    }
    Ok(block)
}
pub unsafe fn copy(hwnd: HWND, img: &Pixels) -> Result<()> {
    let mut block = prepare_dib(img)?;
    for i in 0..5 {
        match OpenClipboard(Some(hwnd)) {
            Ok(()) => break,
            Err(e) if i == 4 => return Err(e),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
    let _open = Clipboard;
    EmptyClipboard()?;
    const CF_DIB: u32 = 8;
    SetClipboardData(CF_DIB, Some(HANDLE(block.0.unwrap().0)))?;
    block.0 = None;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn win32_dib_is_unlocked_and_ready_to_transfer() {
        unsafe {
            let src = Pixels::new(7, 3, (0..84).collect()).unwrap();
            let data = prepare_dib(&src).unwrap();
            let h = data.0.unwrap();
            assert_eq!(GlobalFlags(h) & 0xff, 0); // the clipboard must not receive a locked HGLOBAL
            let p = GlobalLock(h);
            assert!(!p.is_null());
            assert_eq!(
                std::slice::from_raw_parts(p.cast::<u8>(), src.dib().len()),
                src.dib()
            );
            let _ = GlobalUnlock(h);
        }
    }
}
