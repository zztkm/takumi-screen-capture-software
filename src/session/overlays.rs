use super::selection::Mode;
use super::{cancel, error, finish, show_editor, with};
use crate::{platform::capture, redraw, state};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
pub(super) unsafe fn hide_peek(h: HWND) {
    let _ = KillTimer(Some(h), 1);
    let _ = ShowWindow(h, SW_HIDE);
}
pub(super) unsafe fn show_peek(h: HWND, work: RECT) {
    let mon = MonitorFromRect(&work, MONITOR_DEFAULTTONEAREST);
    let (mut dx, mut dy) = (96, 96);
    let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let k = dx.max(96) as f32 / 96.;
    let (w, hg) = ((246. * k) as i32, (104. * k) as i32);
    let _ = SetWindowPos(
        h,
        Some(HWND_TOPMOST),
        work.right - w - 16,
        work.bottom - hg - 16,
        w,
        hg,
        SWP_SHOWWINDOW | SWP_NOACTIVATE,
    );
    redraw(h);
    SetTimer(Some(h), 1, 4800, None);
}
fn point(lp: LPARAM) -> (i32, i32) {
    let v = lp.0 as u32;
    ((v as u16 as i16) as i32, ((v >> 16) as i16) as i32)
}
unsafe fn label(dc: HDC, r: RECT, text: &str) {
    let _ = FillRect(dc, &r, GetSysColorBrush(COLOR_INFOBK));
    let old = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
    let _ = SetTextColor(dc, COLORREF(GetSysColor(COLOR_INFOTEXT)));
    let _ = SetBkMode(dc, TRANSPARENT);
    let mut rect = r;
    let mut txt = text.encode_utf16().collect::<Vec<_>>();
    DrawTextW(
        dc,
        &mut txt,
        &mut rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(dc, old);
}
pub(super) unsafe extern "system" fn overlay_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            with(|l| {
                if let Some(s) = &l.selection {
                    let (w, ht) = s.image.size();
                    capture::blit(
                        dc,
                        &s.image,
                        RECT {
                            left: 0,
                            top: 0,
                            right: w as i32,
                            bottom: ht as i32,
                        },
                    );
                    let region = s.region(s.pos);
                    if let Some(r) = region {
                        let mut box_ = RECT {
                            left: r.x as i32,
                            top: r.y as i32,
                            right: (r.x + r.w) as i32,
                            bottom: (r.y + r.h) as i32,
                        };
                        FrameRect(dc, &box_, HBRUSH(GetStockObject(WHITE_BRUSH).0));
                        box_.left += 1;
                        box_.top += 1;
                        box_.right -= 1;
                        box_.bottom -= 1;
                        FrameRect(dc, &box_, GetSysColorBrush(COLOR_HIGHLIGHT));
                    }
                    let text = if let Some(r) = region {
                        format!("{} × {} px  ·  離して確定", r.w, r.h)
                    } else {
                        format!(
                            "{}   |   ドラッグして選択   ·   Esc で中止",
                            if s.mode == Mode::Annotate {
                                "注釈付き撮影"
                            } else {
                                "範囲をコピー"
                            }
                        )
                    };
                    let x = w as i32 / 2;
                    label(
                        dc,
                        RECT {
                            left: x - 205,
                            top: 16,
                            right: x + 205,
                            bottom: 48,
                        },
                        &text,
                    );
                }
            });
            let _ = EndPaint(h, &ps);
        }
        WM_LBUTTONDOWN => {
            with(|l| {
                if let Some(s) = &mut l.selection {
                    s.start = Some(point(lp));
                    s.pos = point(lp);
                }
            });
            let _ = SetCapture(h);
            redraw(h);
        }
        WM_MOUSEMOVE => {
            if with(|l| {
                l.selection.as_mut().is_some_and(|s| {
                    s.pos = point(lp);
                    s.start.is_some()
                })
            }) == Some(true)
            {
                redraw(h)
            }
        }
        WM_LBUTTONUP => {
            if GetCapture() == h {
                if let Err(e) = finish(point(lp)) {
                    error(h, e)
                }
            }
        }
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => cancel(true),
        WM_RBUTTONUP | WM_CLOSE => cancel(true),
        WM_CANCELMODE | WM_CAPTURECHANGED => cancel(false),
        WM_ACTIVATE if wp.0 & 0xffff == 0 => cancel(false),
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}
pub(super) unsafe extern "system" fn peek_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => hide_peek(h),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            FillRect(dc, &r, GetSysColorBrush(COLOR_WINDOW));
            if let Some(src) = state(|s| s.ui.image()) {
                let (w, ht) = src.size();
                let z = ((r.right - 12) as f32 / w as f32).min((r.bottom - 34) as f32 / ht as f32);
                let iw = (w as f32 * z) as i32;
                let ih = (ht as f32 * z) as i32;
                capture::blit(
                    dc,
                    &src,
                    RECT {
                        left: (r.right - iw) / 2,
                        top: 4,
                        right: (r.right + iw) / 2,
                        bottom: 4 + ih,
                    },
                );
            }
            label(
                dc,
                RECT {
                    top: r.bottom - 28,
                    ..r
                },
                "コピーしました  ·  クリックで注釈",
            );
            FrameRect(dc, &r, GetSysColorBrush(COLOR_HIGHLIGHT));
            let _ = EndPaint(h, &ps);
        }
        WM_LBUTTONUP => {
            if let Some(main) = with(|s| s.main) {
                show_editor(main, h)
            }
        }
        WM_RBUTTONUP => hide_peek(h),
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}
