#![windows_subsystem = "windows"]
mod live;
use capture_editor_look::{
    editor::{Action, Editor, Layout, Tool},
    gpu::{Gpu, Point},
};
use std::{cell::RefCell, mem::size_of};
use windows::{
    core::{w, Error, Result, HSTRING},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

struct State {
    gpu: Gpu,
    ui: Editor,
    pressed: Option<Action>,
}
thread_local! {static STATE:RefCell<Option<State>>=const{RefCell::new(None)};}
fn state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}
unsafe fn dimensions(hwnd: HWND) -> (u32, u32, f32) {
    let mut r = RECT::default();
    let _ = GetClientRect(hwnd, &mut r);
    (
        r.right.max(0) as u32,
        r.bottom.max(0) as u32,
        GetDpiForWindow(hwnd).max(96) as f32,
    )
}
unsafe fn layout(hwnd: HWND, lp: LPARAM) -> (Layout, Point) {
    let (w, h, dpi) = dimensions(hwnd);
    let scale = 96. / dpi;
    let raw = lp.0 as u32;
    (
        state(|s| s.ui.layout(w as f32 * scale, h as f32 * scale))
            .unwrap_or_else(|| Layout::new(w as f32 * scale, h as f32 * scale)),
        (
            (raw as u16 as i16) as f32 * scale,
            ((raw >> 16) as i16) as f32 * scale,
        ),
    )
}
unsafe fn redraw(h: HWND) {
    let _ = InvalidateRect(Some(h), None, false);
}
unsafe fn paint(st: &mut State, h: HWND) -> Result<()> {
    let (w, ht, dpi) = dimensions(h);
    if w == 0 || ht == 0 {
        return Ok(());
    }
    let l = st.ui.layout(w as f32 * 96. / dpi, ht as f32 * 96. / dpi);
    let driver = st.gpu.driver;
    let mut p = st.gpu.begin(w, ht, dpi)?;
    st.ui.paint(&mut p, &l, driver)?;
    st.gpu.end()
}
unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(v) = live::handle(h, msg, wp, lp) {
        return v;
    }
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(h), None);
            if let Some(Err(err)) = state(|s| paint(s, h)) {
                let _ = MessageBoxW(
                    Some(h),
                    &HSTRING::from(format!("描画できませんでした: {err}")),
                    w!("Capture Studio"),
                    MB_ICONERROR,
                );
                PostQuitMessage(1);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            redraw(h);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(lp.0 as *mut MINMAXINFO);
            let scale = GetDpiForWindow(h).max(96) as f32 / 96.;
            m.ptMinTrackSize = POINT {
                x: (830. * scale) as i32,
                y: (548. * scale) as i32,
            };
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let r = *(lp.0 as *const RECT);
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            redraw(h);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (l, p) = layout(h, lp);
            let hit = l.hit(p);
            let dirty = state(|s| {
                let changed = s.ui.hover != hit;
                s.ui.hover = hit;
                s.ui.drag(l.paper, p) || changed
            });
            if dirty == Some(true) {
                redraw(h)
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                ..Default::default()
            };
            let _ = TrackMouseEvent(&mut track);
            LRESULT(0)
        }
        0x02A3 => {
            state(|s| s.ui.hover = None);
            redraw(h);
            LRESULT(0)
        } // WM_MOUSELEAVE
        WM_LBUTTONDOWN => {
            let (l, p) = layout(h, lp);
            if state(|s| {
                s.ui.focus = None;
                s.pressed = l.hit(p);
                s.pressed.is_some() || s.ui.start(l.paper, p)
            }) == Some(true)
            {
                let _ = SetCapture(h);
                redraw(h);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (l, p) = layout(h, lp);
            let copy = state(|s| {
                if let Some(a) = s.pressed.take() {
                    if Some(a) == l.hit(p) {
                        s.ui.activate(a);
                        return a == Action::Copy;
                    }
                } else {
                    s.ui.drag(l.paper, p);
                    s.ui.finish()
                }
                false
            });
            if GetCapture() == h {
                let _ = ReleaseCapture();
            }
            if copy == Some(true) {
                live::copy_editor(h);
            }
            redraw(h);
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            state(|s| {
                s.pressed = None;
                s.ui.cancel()
            });
            redraw(h);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wp.0 == VK_TAB.0 as usize && GetCapture() != h {
                let (l, _) = layout(h, LPARAM(0));
                state(|s| s.ui.tab(&l, GetKeyState(VK_SHIFT.0 as i32) < 0));
                redraw(h);
                return LRESULT(0);
            }
            if live::active()
                && GetCapture() != h
                && wp.0 == 0x43
                && GetKeyState(VK_CONTROL.0 as i32) < 0
                && lp.0 & (1 << 30) == 0
            {
                live::copy_editor(h);
                return LRESULT(0);
            }
            let action = match wp.0 {
                0x31 => Some(Action::Tool(Tool::Arrow)),
                0x32 => Some(Action::Tool(Tool::Frame)),
                0x20 | 0x0d if lp.0 & (1 << 30) == 0 && GetCapture() != h => state(|s| s.ui.focus)
                    .flatten()
                    .or((wp.0 == 0x20).then_some(Action::Compare)),
                0x5a if GetKeyState(VK_CONTROL.0 as i32) < 0 => Some(Action::Undo),
                0x1b => {
                    state(|s| {
                        s.pressed = None;
                        s.ui.cancel()
                    });
                    if GetCapture() == h {
                        let _ = ReleaseCapture();
                    }
                    None
                }
                _ => None,
            };
            if let Some(a) = action {
                state(|s| s.ui.activate(a));
                if a == Action::Copy {
                    live::copy_editor(h)
                }
            }
            redraw(h);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}
unsafe fn run() -> Result<i32> {
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    let instance: HINSTANCE = GetModuleHandleW(None)?.into();
    let class = w!("CaptureStudioLookPrototype");
    let wc = WNDCLASSW {
        hInstance: instance,
        lpszClassName: class,
        lpfnWndProc: Some(proc),
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        style: CS_HREDRAW | CS_VREDRAW,
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return Err(Error::from_thread());
    }
    let scale = GetDpiForSystem() as f32 / 96.;
    let width = (1080. * scale) as i32;
    let height = (675. * scale) as i32;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class,
        w!("Capture Studio  —  注釈エディター"),
        WS_OVERLAPPEDWINDOW,
        (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
        (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
        width,
        height,
        None,
        None,
        Some(instance),
        None,
    )?;
    let icons = capture_editor_look::icon::AppIcons::load(instance)?;
    icons.set_window(hwnd);
    let gpu = Gpu::new(hwnd)?;
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            gpu,
            ui: Editor::default(),
            pressed: None,
        })
    });
    if std::env::args().any(|a| a == "--live") {
        live::init(hwnd, instance, icons.small())?;
    } else {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = UpdateWindow(hwnd);
    }
    let mut msg = MSG::default();
    loop {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(Error::from_thread()),
            0 => break,
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    STATE.with(|s| {
        s.borrow_mut().take();
    });
    CoUninitialize();
    Ok(msg.wParam.0 as i32)
}
fn main() {
    unsafe {
        match run() {
            Ok(0) => {}
            Ok(code) => std::process::exit(code),
            Err(e) => {
                let _ = MessageBoxW(
                    None,
                    &HSTRING::from(format!("起動できませんでした: {e}")),
                    w!("Capture Studio"),
                    MB_ICONERROR,
                );
                std::process::exit(1)
            }
        }
    }
}
