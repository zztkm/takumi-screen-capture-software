use crate::pixels::Pixels;
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::*,
        System::{DataExchange::*, Memory::*},
    },
};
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
            let expected = src.dib();
            assert!(GlobalSize(h) >= expected.len());
            let p = GlobalLock(h);
            assert!(!p.is_null());
            assert_eq!(
                std::slice::from_raw_parts(p.cast::<u8>(), expected.len()),
                expected
            );
            let _ = GlobalUnlock(h);
        }
    }
}
