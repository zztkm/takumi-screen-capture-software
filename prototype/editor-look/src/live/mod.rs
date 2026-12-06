//! Interactive prototype. No capture is performed by startup, timers, or repaint.
mod io;
use super::{redraw, state};
use capture_editor_look::{
    editor::Editor,
    pixels::{Pixels, Region},
};
use std::{cell::RefCell, mem::size_of, rc::Rc};
use windows::{
    core::{w, Error, Result, HSTRING},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};
const TRAY: u32 = WM_APP + 1;
const QUICK: usize = 1;
const EDIT: usize = 2;
const RECENT: usize = 3;
const QUIT: usize = 4;
struct Selection {
    image: Pixels,
    start: Option<(i32, i32)>,
    pos: (i32, i32),
    edit: bool,
}
struct Live {
    main: HWND,
    overlay: HWND,
    peek: HWND,
    previous: HWND,
    work: RECT,
    selection: Option<Selection>,
}
thread_local! {static LIVE:RefCell<Option<Live>>=const{RefCell::new(None)};}
fn with<T>(f: impl FnOnce(&mut Live) -> T) -> Option<T> {
    LIVE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}
pub fn active() -> bool {
    with(|_| ()).is_some()
}
fn put<const N: usize>(s: &str, out: &mut [u16; N]) {
    for (d, c) in out[..N - 1].iter_mut().zip(s.encode_utf16()) {
        *d = c
    }
}
unsafe fn icon(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        ..Default::default()
    }
}
unsafe fn tip(h: HWND, msg: &str) {
    let mut i = icon(h);
    i.uFlags = NIF_INFO;
    i.dwInfoFlags = NIIF_INFO;
    put("Capture Studio", &mut i.szInfoTitle);
    put(msg, &mut i.szInfo);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &i);
}
unsafe fn error(h: HWND, e: Error) {
    let _ = MessageBoxW(
        Some(h),
        &HSTRING::from(e.to_string()),
        w!("Capture Studio"),
        MB_ICONERROR,
    );
}
pub unsafe fn init(main: HWND, ins: HINSTANCE, app_icon: HICON) -> Result<()> {
    let mut windows = Vec::new();
    for (class, proc, ex, cursor) in [
        (
            w!("CaptureStudioSelection"),
            overlay_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            IDC_CROSS,
        ),
        (
            w!("CaptureStudioPreview"),
            peek_proc,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            IDC_HAND,
        ),
    ] {
        if RegisterClassW(&WNDCLASSW {
            hInstance: ins,
            lpszClassName: class,
            lpfnWndProc: Some(proc),
            hCursor: LoadCursorW(None, cursor)?,
            ..Default::default()
        }) == 0
        {
            return Err(Error::from_thread());
        }
        windows.push(CreateWindowExW(
            ex,
            class,
            w!("Capture Studio"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(ins),
            None,
        )?);
    }
    let mut i = icon(main);
    i.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    i.uCallbackMessage = TRAY;
    i.hIcon = app_icon;
    put("Capture Studio  ·  範囲撮影 / 注釈", &mut i.szTip);
    Shell_NotifyIconW(NIM_ADD, &i).ok()?;
    LIVE.with(|s| {
        *s.borrow_mut() = Some(Live {
            main,
            overlay: windows[0],
            peek: windows[1],
            previous: HWND::default(),
            work: RECT::default(),
            selection: None,
        })
    });
    let keys = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
    let a = RegisterHotKey(Some(main), QUICK as i32, keys, VK_F7.0 as u32);
    let b = RegisterHotKey(Some(main), EDIT as i32, keys, VK_F8.0 as u32);
    if a.is_err() || b.is_err() {
        let msg = format!(
            "ホットキーを登録できません: {} {}\n通知領域のメニューから撮影できます。",
            if a.is_err() { "Ctrl+Shift+F7" } else { "" },
            if b.is_err() { "Ctrl+Shift+F8" } else { "" }
        );
        let _ = MessageBoxW(
            None,
            &HSTRING::from(msg),
            w!("Capture Studio"),
            MB_ICONWARNING,
        );
    } else {
        tip(
            main,
            "Ctrl+Shift+F7: 範囲をコピー　／　Ctrl+Shift+F8: 注釈してコピー",
        );
    }
    Ok(())
}
unsafe fn restore(previous: HWND) {
    if !previous.is_invalid()
        && IsWindow(Some(previous)).as_bool()
        && IsWindowVisible(previous).as_bool()
    {
        let _ = SetForegroundWindow(previous);
    }
}
unsafe fn hide_peek(h: HWND) {
    let _ = KillTimer(Some(h), 1);
    let _ = ShowWindow(h, SW_HIDE);
}
unsafe fn start(edit: bool, previous: HWND) -> Result<()> {
    let Some((main, overlay, peek, busy)) =
        with(|s| (s.main, s.overlay, s.peek, s.selection.is_some()))
    else {
        return Ok(());
    };
    if busy {
        return Ok(());
    }
    if IsWindowVisible(main).as_bool() {
        tip(
            main,
            "編集中です。コピーするか、エディターを閉じてから撮影してください。",
        );
        return Ok(());
    }
    hide_peek(peek);
    let _ = DwmFlush();
    let (r, work, image) = io::freeze()?;
    with(|s| {
        s.previous = previous;
        s.work = work;
        s.selection = Some(Selection {
            image,
            start: None,
            pos: (0, 0),
            edit,
        })
    });
    if let Err(e) = SetWindowPos(
        overlay,
        Some(HWND_TOPMOST),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        SWP_SHOWWINDOW,
    ) {
        with(|s| s.selection = None);
        return Err(e);
    }
    let _ = SetForegroundWindow(overlay);
    let _ = SetFocus(Some(overlay));
    redraw(overlay);
    Ok(())
}
unsafe fn cancel(focus: bool) {
    if let Some(Some((h, prev))) = with(|s| s.selection.take().map(|_| (s.overlay, s.previous))) {
        if GetCapture() == h {
            let _ = ReleaseCapture();
        }
        let _ = ShowWindow(h, SW_HIDE);
        if focus {
            restore(prev)
        }
    }
}
unsafe fn show_editor(main: HWND, peek: HWND) {
    hide_peek(peek);
    let _ = ShowWindow(main, SW_RESTORE);
    let _ = SetForegroundWindow(main);
    redraw(main);
}
unsafe fn show_peek(h: HWND, work: RECT) {
    let k = GetDpiForWindow(h).max(96) as f32 / 96.;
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
unsafe fn finish(p: (i32, i32)) -> Result<()> {
    let Some(Some((s, h, prev, main, peek, work))) = with(|l| {
        l.selection
            .take()
            .map(|s| (s, l.overlay, l.previous, l.main, l.peek, l.work))
    }) else {
        return Ok(());
    };
    if GetCapture() == h {
        let _ = ReleaseCapture();
    }
    let _ = ShowWindow(h, SW_HIDE);
    let (w, ht) = s.image.size();
    let Some(r) = s.start.and_then(|a| Region::between(a, p, w, ht)) else {
        restore(prev);
        return Ok(());
    };
    let image = Rc::new(s.image.crop(r)?);
    let edit = s.edit;
    drop(s); // release the full monitor before editing
    state(|st| {
        st.gpu.forget_bitmap();
        st.ui = Editor::captured(image.clone());
        st.pressed = None;
    });
    if edit {
        show_editor(main, peek)
    } else {
        match io::copy(main, &image) {
            Ok(()) => {
                restore(prev);
                show_peek(peek, work)
            }
            Err(e) => {
                show_editor(main, peek);
                return Err(e);
            }
        }
    }
    Ok(())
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
unsafe extern "system" fn overlay_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            with(|l| {
                if let Some(s) = &l.selection {
                    let (w, ht) = s.image.size();
                    io::blit(
                        dc,
                        &s.image,
                        RECT {
                            left: 0,
                            top: 0,
                            right: w as i32,
                            bottom: ht as i32,
                        },
                    );
                    let region = s.start.and_then(|a| Region::between(a, s.pos, w, ht));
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
                            if s.edit {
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
unsafe extern "system" fn peek_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
            if let Some(Some(src)) = state(|s| s.ui.image()) {
                let (w, ht) = src.size();
                let z = ((r.right - 12) as f32 / w as f32).min((r.bottom - 34) as f32 / ht as f32);
                let iw = (w as f32 * z) as i32;
                let ih = (ht as f32 * z) as i32;
                io::blit(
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
pub unsafe fn copy_editor(h: HWND) {
    let Some(img) = state(|s| s.ui.flattened()) else {
        return;
    };
    match img.and_then(|image| io::copy(h, &image)) {
        Ok(()) => {
            let _ = ShowWindow(h, SW_HIDE);
            if let Some(prev) = with(|s| s.previous) {
                restore(prev)
            }
        }
        Err(e) => error(h, e),
    }
}
unsafe fn menu(h: HWND) -> Result<()> {
    let previous = GetForegroundWindow();
    let m = CreatePopupMenu()?;
    let result = (|| -> Result<()> {
        AppendMenuW(m, MF_STRING, QUICK, w!("範囲をコピー\tCtrl+Shift+F7"))?;
        AppendMenuW(m, MF_STRING, EDIT, w!("注釈付き撮影\tCtrl+Shift+F8"))?;
        let has = state(|s| s.ui.image().is_some()) == Some(true);
        AppendMenuW(
            m,
            if has { MF_STRING } else { MF_GRAYED },
            RECENT,
            w!("直前の画像を開く"),
        )?;
        AppendMenuW(m, MF_SEPARATOR, 0, None)?;
        AppendMenuW(m, MF_STRING, QUIT, w!("終了"))?;
        let mut p = POINT::default();
        GetCursorPos(&mut p)?;
        let _ = SetForegroundWindow(h);
        let choice =
            TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None).0 as usize;
        let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
        match choice {
            QUICK | EDIT => start(choice == EDIT, previous)?,
            RECENT => {
                if let Some(peek) = with(|s| {
                    s.previous = previous;
                    s.peek
                }) {
                    show_editor(h, peek)
                }
            }
            QUIT => {
                let _ = DestroyWindow(h);
            }
            _ => {}
        }
        Ok(())
    })();
    let _ = DestroyMenu(m);
    result
}
pub unsafe fn handle(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !active() {
        return None;
    }
    match msg {
        WM_HOTKEY if wp.0 == QUICK || wp.0 == EDIT => {
            if let Err(e) = start(wp.0 == EDIT, GetForegroundWindow()) {
                error(h, e)
            }
        }
        TRAY if matches!(lp.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => {
            if let Err(e) = menu(h) {
                error(h, e)
            }
        }
        WM_CLOSE => {
            let _ = ShowWindow(h, SW_HIDE);
            if let Some(prev) = with(|s| s.previous) {
                restore(prev)
            }
        }
        WM_DESTROY => {
            for id in [QUICK, EDIT] {
                let _ = UnregisterHotKey(Some(h), id as i32);
            }
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon(h));
            if let Some((o, p)) = with(|s| (s.overlay, s.peek)) {
                let _ = DestroyWindow(o);
                let _ = DestroyWindow(p);
            }
            LIVE.with(|s| s.borrow_mut().take());
            return None;
        }
        _ => return None,
    }
    Some(LRESULT(0))
}
