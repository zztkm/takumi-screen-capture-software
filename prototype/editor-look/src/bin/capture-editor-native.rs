#![windows_subsystem = "windows"]
//! Comparison B: the GPU swap chain belongs only to the canvas child HWND.
use capture_editor_look::{
    editor::{Action, Editor, Tool},
    gpu::{Box2, Gpu, Point},
};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const ARROW: i32 = 101;
const FRAME: i32 = 102;
const UNDO: i32 = 103;
const COMPARE: i32 = 104;
const COLOR: i32 = 105;
const THIN: i32 = 106;
const MID: i32 = 107;
const THICK: i32 = 108;
const CANVAS: i32 = 200;
const STATUS: i32 = 201;
const TOOL_LABEL: i32 = 202;
const PREVIEW: i32 = 203;
const SETTINGS: i32 = 204;
const COLOR_LABEL: i32 = 205;
const WIDTH_LABEL: i32 = 206;
const HELP_GROUP: i32 = 207;
const HELP_TEXT: i32 = 208;
const CANVAS_CLASS: PCWSTR = w!("CaptureStudioNativeCanvas");
struct Model {
    ui: Editor,
    gpu: Gpu,
}
thread_local! {static MODEL:RefCell<Option<Model>>=const{RefCell::new(None)};static FONT:Cell<HFONT>=const{Cell::new(HFONT(std::ptr::null_mut()))};}
fn model<T>(f: impl FnOnce(&mut Model) -> T) -> Option<T> {
    MODEL.with(|m| m.try_borrow_mut().ok()?.as_mut().map(f))
}
unsafe fn dlg(h: HWND, id: i32) -> Option<HWND> {
    GetDlgItem(Some(h), id).ok()
}
unsafe fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> LRESULT {
    SendMessageW(h, msg, Some(WPARAM(wp)), Some(LPARAM(lp)))
}
unsafe fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    r
}
unsafe fn scale(h: HWND) -> f32 {
    GetDpiForWindow(h).max(96) as f32 / 96.
}
unsafe fn redraw(h: HWND) {
    let _ = InvalidateRect(Some(h), None, false);
}
unsafe fn child(
    h: HWND,
    id: i32,
    class: PCWSTR,
    title: &str,
    flags: u32,
    instance: HINSTANCE,
) -> Result<HWND> {
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        &HSTRING::from(title),
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(flags),
        0,
        0,
        1,
        1,
        Some(h),
        Some(HMENU(id as usize as *mut _)),
        Some(instance),
        None,
    )
}
unsafe fn build_controls(h: HWND, ins: HINSTANCE) -> Result<HWND> {
    let button = w!("BUTTON");
    let label = w!("STATIC");
    let tab = WS_TABSTOP.0;
    let group = WS_GROUP.0;
    child(h, TOOL_LABEL, label, "ツール", group, ins)?;
    child(
        h,
        ARROW,
        button,
        "矢印(&A)",
        group | tab | BS_AUTORADIOBUTTON as u32,
        ins,
    )?;
    child(h, FRAME, button, "四角(&R)", BS_AUTORADIOBUTTON as u32, ins)?;
    child(h, UNDO, button, "元に戻す(&U)", group | tab, ins)?;
    child(
        h,
        COMPARE,
        button,
        "元画像と比較(&O)",
        group | tab | BS_AUTOCHECKBOX as u32,
        ins,
    )?;
    child(h, PREVIEW, label, "プレビュー  ·  サンプル画像", 0, ins)?;
    child(
        h,
        SETTINGS,
        button,
        "ツールの設定",
        group | BS_GROUPBOX as u32,
        ins,
    )?;
    child(h, COLOR_LABEL, label, "線の色(&C)", 0, ins)?;
    let combo = child(
        h,
        COLOR,
        w!("COMBOBOX"),
        "",
        group | tab | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32,
        ins,
    )?;
    for name in ["朱色", "ブルー", "グリーン", "パープル", "チャコール"] {
        let s = HSTRING::from(name);
        send(combo, CB_ADDSTRING, 0, s.as_ptr() as isize);
    }
    send(combo, CB_SETCURSEL, 0, 0);
    child(h, WIDTH_LABEL, label, "線の太さ", 0, ins)?;
    for (id, name) in [(THIN, "細"), (MID, "中"), (THICK, "太")] {
        child(
            h,
            id,
            button,
            name,
            BS_AUTORADIOBUTTON as u32
                | if id == THIN {
                    group
                } else if id == MID {
                    tab
                } else {
                    0
                },
            ins,
        )?;
    }
    child(
        h,
        HELP_GROUP,
        button,
        "描き方",
        group | BS_GROUPBOX as u32,
        ins,
    )?;
    child(h, HELP_TEXT, label, "", 0, ins)?;
    let canvas = child(h, CANVAS, CANVAS_CLASS, "注釈キャンバス", group, ins)?;
    child(h, STATUS, STATUSCLASSNAMEW, "", SBARS_SIZEGRIP, ins)?;
    let _ = CheckRadioButton(h, THIN, THICK, MID);
    Ok(canvas)
}
unsafe fn apply_font(h: HWND) -> Result<()> {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    SystemParametersInfoForDpi(
        SPI_GETNONCLIENTMETRICS.0,
        metrics.cbSize,
        Some((&mut metrics as *mut NONCLIENTMETRICSW).cast()),
        0,
        GetDpiForWindow(h),
    )?;
    // Match the Japanese preview's UI face, while keeping native control metrics and rendering.
    let lf = &mut metrics.lfMessageFont;
    lf.lfFaceName = [0; 32];
    for (dst, ch) in lf.lfFaceName.iter_mut().zip("Yu Gothic UI".encode_utf16()) {
        *dst = ch;
    }
    lf.lfHeight = lf.lfHeight.min(-(14.0 * scale(h)).round() as i32);
    lf.lfQuality = CLEARTYPE_QUALITY;
    let font = CreateFontIndirectW(lf);
    if font.is_invalid() {
        return Err(Error::from_thread());
    }
    for id in (ARROW..=THICK).chain(STATUS..=HELP_TEXT) {
        if let Some(c) = dlg(h, id) {
            send(c, WM_SETFONT, font.0 as usize, 1);
        }
    }
    FONT.with(|f| {
        let old = f.replace(font);
        if !old.is_invalid() {
            let _ = DeleteObject(old.into());
        }
    });
    Ok(())
}
unsafe fn arrange(h: HWND) {
    let r = rect(h);
    let k = scale(h);
    let (w, ht) = (r.right as f32 / k, r.bottom as f32 / k);
    let side = w - 228.;
    let pos = |id, x: f32, y: f32, ww: f32, hh: f32| {
        if let Some(c) = dlg(h, id) {
            let _ = MoveWindow(
                c,
                (x * k).round() as i32,
                (y * k).round() as i32,
                (ww * k).round().max(1.) as i32,
                (hh * k).round().max(1.) as i32,
                true,
            );
        }
    };
    pos(TOOL_LABEL, 20., 19., 46., 24.);
    pos(ARROW, 76., 10., 82., 34.);
    pos(FRAME, 164., 10., 84., 34.);
    pos(UNDO, 263., 10., 111., 32.);
    pos(COMPARE, w - 155., 10., 145., 34.);
    pos(PREVIEW, 20., 63., side - 32., 26.);
    pos(SETTINGS, side + 5., 53., 208., 195.);
    pos(COLOR_LABEL, side + 22., 85., 160., 22.);
    pos(COLOR, side + 22., 110., 171., 150.);
    pos(WIDTH_LABEL, side + 22., 165., 170., 21.);
    for (i, id) in [THIN, MID, THICK].into_iter().enumerate() {
        pos(id, side + 22. + i as f32 * 58., 190., 53., 28.);
    }
    pos(HELP_GROUP, side + 5., 266., 208., 105.);
    pos(HELP_TEXT, side + 22., 298., 185., 58.);
    if let Some(bar) = dlg(h, STATUS) {
        send(bar, WM_SIZE, 0, 0);
        let edges = [(side * k) as i32, -1];
        send(bar, SB_SETPARTS, 2, edges.as_ptr() as isize);
    }
    let foot = dlg(h, STATUS)
        .map(|c| rect(c).bottom as f32 / k)
        .unwrap_or(24.);
    pos(CANVAS, 0., 90., side, (ht - 90. - foot).max(1.));
    if let Some(c) = dlg(h, CANVAS) {
        redraw(c)
    }
}
unsafe fn refresh(h: HWND) {
    let Some((t, orig, n, driver)) =
        model(|m| (m.ui.tool(), m.ui.original, m.ui.mark_count(), m.gpu.driver))
    else {
        return;
    };
    let _ = CheckRadioButton(
        h,
        ARROW,
        FRAME,
        if t == Tool::Arrow { ARROW } else { FRAME },
    );
    if let Some(c) = dlg(h, COMPARE) {
        send(c, BM_SETCHECK, orig as usize, 0);
    }
    if let Some(c) = dlg(h, UNDO) {
        let _ = EnableWindow(c, n != 0);
    }
    let menu = GetMenu(h);
    let _ = EnableMenuItem(
        menu,
        UNDO as u32,
        if n != 0 { MF_ENABLED } else { MF_GRAYED },
    );
    CheckMenuItem(
        menu,
        COMPARE as u32,
        if orig { MF_CHECKED.0 } else { MF_UNCHECKED.0 },
    );
    if let Some(c) = dlg(h, HELP_TEXT) {
        let _ = SetWindowTextW(
            c,
            if t == Tool::Arrow {
                w!("始点から先端までドラッグ。\r\nEsc で描画をキャンセル。")
            } else {
                w!("対角の角までドラッグ。\r\nEsc で描画をキャンセル。")
            },
        );
    }
    if let Some(c) = dlg(h, PREVIEW) {
        let _ = SetWindowTextW(
            c,
            if orig {
                w!("プレビュー  ·  元画像を表示中")
            } else {
                w!("プレビュー  ·  サンプル画像")
            },
        );
    }
    if let Some(bar) = dlg(h, STATUS) {
        let s = HSTRING::from(format!("  {driver}   ·   注釈 {n} 件"));
        send(
            bar,
            SB_SETTEXTW,
            0,
            w!("  サンプル  /  640 × 360 px").as_ptr() as isize,
        );
        send(bar, SB_SETTEXTW, 1, s.as_ptr() as isize);
    }
    if let Some(c) = dlg(h, CANVAS) {
        redraw(c)
    }
}
unsafe fn command(h: HWND, id: i32, notify: u32) {
    let action = match id {
        ARROW => Action::Tool(Tool::Arrow),
        FRAME => Action::Tool(Tool::Frame),
        UNDO => Action::Undo,
        COMPARE => Action::Compare,
        THIN..=THICK => Action::Width((id - THIN) as usize),
        COLOR if notify == CBN_SELCHANGE => {
            let Some(c) = dlg(h, COLOR) else { return };
            let i = send(c, CB_GETCURSEL, 0, 0).0;
            if !(0..5).contains(&i) {
                return;
            }
            Action::Color(i as usize)
        }
        _ => return,
    };
    model(|m| m.ui.activate(action));
    refresh(h)
}
fn paper(w: f32, h: f32) -> Box2 {
    let z = ((w - 64.) / 640.).min((h - 30.) / 360.).clamp(0.001, 1.5);
    Box2((w - 640. * z) / 2., (h - 360. * z) / 2., 640. * z, 360. * z)
}
unsafe fn mouse(h: HWND, lp: LPARAM) -> (Box2, Point) {
    let k = scale(h);
    let r = rect(h);
    let v = lp.0 as u32;
    (
        paper(r.right as f32 / k, r.bottom as f32 / k),
        ((v as u16 as i16) as f32 / k, ((v >> 16) as i16) as f32 / k),
    )
}
unsafe fn paint(h: HWND, m: &mut Model) -> Result<()> {
    let r = rect(h);
    if r.right <= 0 || r.bottom <= 0 {
        return Ok(());
    }
    let k = scale(h);
    let (w, ht) = (r.right as f32 / k, r.bottom as f32 / k);
    let mut p = m.gpu.begin(r.right as u32, r.bottom as u32, k * 96.)?;
    p.fill(Box2(0., 0., w, ht), 0xeff2f5);
    m.ui.paint_paper(&mut p, paper(w, ht))?;
    m.gpu.end()
}
unsafe extern "system" fn canvas_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(Some(h), None);
            if let Some(Err(e)) = model(|m| paint(h, m)) {
                let _ = MessageBoxW(
                    Some(h),
                    &HSTRING::from(e.to_string()),
                    w!("描画エラー"),
                    MB_ICONERROR,
                );
                PostQuitMessage(1);
            }
        }
        WM_SIZE => redraw(h),
        WM_LBUTTONDOWN => {
            let (b, p) = mouse(h, lp);
            if model(|m| m.ui.start(b, p)) == Some(true) {
                let _ = SetFocus(Some(h));
                let _ = SetCapture(h);
                redraw(h)
            }
        }
        WM_MOUSEMOVE => {
            if GetCapture() == h {
                let (b, p) = mouse(h, lp);
                if model(|m| m.ui.drag(b, p)) == Some(true) {
                    redraw(h)
                }
            }
        }
        WM_LBUTTONUP => {
            if GetCapture() == h {
                let (b, p) = mouse(h, lp);
                model(|m| {
                    m.ui.drag(b, p);
                    m.ui.finish()
                });
                let _ = ReleaseCapture();
                if let Ok(parent) = GetParent(h) {
                    refresh(parent);
                }
            }
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            model(|m| m.ui.cancel());
            redraw(h)
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}
unsafe extern "system" fn frame_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dc = HDC(wp.0 as *mut _);
            SetTextColor(dc, COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
            SetBkColor(dc, COLORREF(GetSysColor(COLOR_WINDOW)));
            return LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize);
        }
        WM_COMMAND => command(h, (wp.0 & 0xffff) as i32, (wp.0 >> 16) as u32),
        WM_SIZE => arrange(h),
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
            let _ = apply_font(h);
            arrange(h);
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(lp.0 as *mut MINMAXINFO);
            let k = scale(h);
            m.ptMinTrackSize = POINT {
                x: (830. * k) as i32,
                y: (548. * k) as i32,
            };
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}
unsafe fn run() -> Result<i32> {
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    InitCommonControlsEx(&INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES | ICC_BAR_CLASSES,
    })
    .ok()?;
    let ins: HINSTANCE = GetModuleHandleW(None)?.into();
    let frame_class = w!("CaptureStudioNativeShell");
    for (class, proc, cursor, brush) in [
        (
            frame_class,
            frame_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            IDC_ARROW,
            GetSysColorBrush(COLOR_WINDOW),
        ),
        (CANVAS_CLASS, canvas_proc, IDC_CROSS, HBRUSH::default()),
    ] {
        if RegisterClassW(&WNDCLASSW {
            hInstance: ins,
            lpszClassName: class,
            lpfnWndProc: Some(proc),
            hCursor: LoadCursorW(None, cursor)?,
            hbrBackground: brush,
            ..Default::default()
        }) == 0
        {
            return Err(Error::from_thread());
        }
    }
    let menu = CreateMenu()?;
    let edit = CreatePopupMenu()?;
    let view = CreatePopupMenu()?;
    AppendMenuW(edit, MF_STRING, UNDO as usize, w!("元に戻す(&U)\tCtrl+Z"))?;
    AppendMenuW(view, MF_STRING, COMPARE as usize, w!("元画像と比較(&O)"))?;
    AppendMenuW(menu, MF_POPUP, edit.0 as usize, w!("編集(&E)"))?;
    AppendMenuW(menu, MF_POPUP, view.0 as usize, w!("表示(&V)"))?;
    let k = GetDpiForSystem() as f32 / 96.;
    let (w, h) = ((1080. * k) as i32, (675. * k) as i32);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        frame_class,
        w!("Capture Studio  —  注釈エディター［標準部品版］"),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        (GetSystemMetrics(SM_CXSCREEN) - w) / 2,
        (GetSystemMetrics(SM_CYSCREEN) - h) / 2,
        w,
        h,
        None,
        Some(menu),
        Some(ins),
        None,
    )?;
    let icons = capture_editor_look::icon::AppIcons::load(ins)?;
    icons.set_window(hwnd);
    let canvas = build_controls(hwnd, ins)?;
    apply_font(hwnd)?;
    arrange(hwnd);
    let gpu = Gpu::new(canvas)?;
    MODEL.with(|m| {
        *m.borrow_mut() = Some(Model {
            ui: Editor::default(),
            gpu,
        })
    });
    refresh(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    let _ = UpdateWindow(hwnd);
    let mut msg = MSG::default();
    loop {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(Error::from_thread()),
            0 => break,
            _ => {
                if msg.message == WM_KEYDOWN {
                    match msg.wParam.0 {
                        0x5a if GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                            command(hwnd, UNDO, 0);
                            continue;
                        }
                        0x1b if GetCapture() == canvas => {
                            let _ = ReleaseCapture();
                            continue;
                        }
                        _ => {}
                    }
                }
                if !IsDialogMessageW(hwnd, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
    MODEL.with(|m| {
        m.borrow_mut().take();
    });
    FONT.with(|f| {
        let _ = DeleteObject(f.get().into());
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
                    &HSTRING::from(e.to_string()),
                    w!("起動エラー"),
                    MB_ICONERROR,
                );
                std::process::exit(1)
            }
        }
    }
}
