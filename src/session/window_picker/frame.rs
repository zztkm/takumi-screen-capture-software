//! A color-keyed, click-through frame so the strokes stay opaque above the dimmed desktop.
use super::hide_selection_overlay;
use crate::platform::capture;
use windows::{
    core::Result,
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
};

pub(in crate::session) const COLOR_KEY: COLORREF = COLORREF(0x00ff_00ff);
const DARK: COLORREF = COLORREF(0x0000_0000);
const LIGHT: COLORREF = COLORREF(0x00ff_ffff);
const BLUE: COLORREF = COLORREF(0x00e8_7521); // COLORREF stores RGB in low-to-high byte order.

pub(super) unsafe fn set_bounds(h: HWND, bounds: Option<RECT>) -> Result<()> {
    let Some(bounds) = bounds else {
        return hide_selection_overlay(h);
    };
    let (w, height) = capture::dimensions(bounds)?;
    SetWindowPos(
        h,
        Some(HWND_TOPMOST),
        bounds.left,
        bounds.top,
        w as i32,
        height as i32,
        SWP_SHOWWINDOW | SWP_NOACTIVATE,
    )?;
    // Paint the whole new client area, including the keyed center, before returning to input.
    let _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
    Ok(())
}

unsafe fn draw(dc: HDC, mut bounds: RECT, dirty: &RECT) {
    let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
    SetDCBrushColor(dc, COLOR_KEY);
    FillRect(dc, dirty, brush);
    for color in [DARK, DARK, BLUE, BLUE, LIGHT, LIGHT] {
        if IsRectEmpty(&bounds).as_bool() {
            break;
        }
        SetDCBrushColor(dc, color);
        FrameRect(dc, &bounds, brush);
        let _ = InflateRect(&mut bounds, -1, -1);
    }
}

pub(in crate::session) unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut rect = RECT::default();
            if GetClientRect(h, &mut rect).is_ok() {
                draw(dc, rect, &ps.rcPaint);
            }
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_renders_both_contrast_edges_and_leaves_a_keyed_center() {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 16,
                    biHeight: -16,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let previous = SelectObject(dc, bitmap.into());
            let rect = RECT {
                right: 16,
                bottom: 16,
                ..Default::default()
            };
            draw(dc, rect, &rect);
            let scanline = std::array::from_fn(|x| GetPixel(dc, x as i32, 8));
            SelectObject(dc, previous);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            assert_eq!(scanline, [DARK, DARK, BLUE, BLUE, LIGHT, LIGHT, COLOR_KEY]);
        }
    }
}
