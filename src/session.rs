//! Tray, selection and preview window lifecycle. Only an explicit command can start a capture.

// TODO(recording): Add system and microphone audio capture and A/V sync after the video-only MVP.

mod hotkeys;
mod overlays;
mod recording;
mod save_folder;
mod selection;
mod shortcut_dialog;
mod targets;
mod update;
mod window_picker;
use crate::{
    pixels::Pixels,
    platform::{
        capture::{self, ScreenArea, Target},
        clipboard, save_dialog,
    },
    png_file, redraw, set_capture, state,
};
use hotkeys::{Action as ShortcutAction, Bindings, Registration, Shortcuts};
use overlays::{hide_peek, overlay_proc, peek_proc, show_peek};
use save_dialog::Format;
use selection::{Intent, Mode, Selection};
use std::{cell::RefCell, mem::size_of, path::PathBuf, rc::Rc, thread::JoinHandle};
use targets::Kind;
use tscs::drag::Drag;
use update::Channel;
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Dwm::DwmFlush,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};
const TRAY: u32 = WM_APP + 1;
pub const ALREADY_RUNNING: u32 = WM_APP + 2;
const RETRY_TRAY: usize = 7;
const POLL_UPDATE: usize = 8;
const POLL_WINDOW_SHOT: usize = 10;
const RECENT: usize = 3;
const QUIT: usize = 4;
const SAVE_RECENT: usize = 5;
const SETTINGS: usize = 6;
const SET_SAVE_FOLDER: usize = 7;
const RESET_SAVE_FOLDER: usize = 8;
const CHECK_UPDATE: usize = 9;
const CHANNEL_STABLE: usize = 10;
const CHANNEL_DEVELOPMENT: usize = 11;
const SET_MP4_FOLDER: usize = 13;
const RESET_MP4_FOLDER: usize = 14;
// Keep the original registry key so renaming the app does not reset settings.
const SETTINGS_KEY: PCWSTR = w!("Software\\Capture Studio");

struct WindowShot {
    task: JoinHandle<Result<Pixels>>,
    mode: Mode,
    previous: HWND,
    work: RECT,
}

struct Live {
    main: HWND,
    overlay: HWND,
    peek: HWND,
    window_overlay: HWND,
    window_frame: HWND,
    previous: HWND,
    selection: Option<Selection>,
    window_picker: Option<window_picker::Picker>,
    window_shot: Option<WindowShot>,
    app_icon: HICON,
    taskbar_created: u32,
    saving: bool,
    configuring: bool,
    menu_open: bool,
    recording: recording::Recording,
    bindings: Bindings<Registration>,
    png_folder: Option<PathBuf>,
    mp4_folder: Option<PathBuf>,
    update_channel: Channel,
    update_check: Option<JoinHandle<Result<Option<String>>>>,
}
impl Live {
    fn tooltip(&self) -> &'static str {
        if self
            .window_picker
            .as_ref()
            .is_some_and(window_picker::Picker::paused)
        {
            window_picker::PAUSED_TOOLTIP
        } else {
            self.recording.tooltip()
        }
    }
    fn folder(&mut self, format: Format) -> &mut Option<PathBuf> {
        match format {
            Format::Png => &mut self.png_folder,
            Format::Mp4 => &mut self.mp4_folder,
        }
    }
    fn capture_busy(&self) -> bool {
        self.selection.is_some()
            || self.window_picker.is_some()
            || self.window_shot.is_some()
            || self.saving
            || self.configuring
            || self.menu_open
            || self.recording.active()
    }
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
    put("TSCS", &mut i.szInfoTitle);
    put(msg, &mut i.szInfo);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &i);
}
unsafe fn error(h: HWND, e: Error) {
    let _ = MessageBoxW(
        Some(h),
        &HSTRING::from(e.to_string()),
        w!("TSCS"),
        MB_ICONERROR,
    );
}
unsafe fn set_tooltip(h: HWND, msg: &str) {
    let mut i = icon(h);
    i.uFlags = NIF_TIP;
    put(msg, &mut i.szTip);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &i);
}
unsafe fn add_icon(main: HWND, app_icon: HICON) -> Result<()> {
    let mut i = icon(main);
    i.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    i.uCallbackMessage = TRAY;
    i.hIcon = app_icon;
    put(
        with(|s| s.tooltip()).unwrap_or("TSCS  ·  画面撮影 / 録画"),
        &mut i.szTip,
    );
    if Shell_NotifyIconW(NIM_ADD, &i).as_bool() {
        Ok(())
    } else {
        Shell_NotifyIconW(NIM_MODIFY, &i).ok()
    }
}
pub unsafe fn init(main: HWND, ins: HINSTANCE, app_icon: HICON) -> Result<()> {
    let mut windows = Vec::new();
    for (class, proc, ex, cursor) in [
        (
            w!("CaptureStudioSelection"),
            overlay_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            IDC_CROSS,
        ),
        (
            w!("CaptureStudioPreview"),
            peek_proc,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            IDC_HAND,
        ),
        (
            w!("CaptureStudioWindowPicker"),
            window_picker::proc,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            IDC_CROSS,
        ),
        (
            w!("CaptureStudioWindowFrame"),
            window_picker::frame::proc,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            IDC_CROSS,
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
            w!("TSCS"),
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
    // Nonzero opacity keeps the whole overlay hittable for mouse input while the desktop stays live.
    SetLayeredWindowAttributes(windows[0], COLORREF(0), 96, LWA_ALPHA)?;
    SetLayeredWindowAttributes(windows[2], COLORREF(0), 64, LWA_ALPHA)?;
    // The frame's center is transparent, but its strokes are not dimmed with the input overlay.
    SetLayeredWindowAttributes(
        windows[3],
        window_picker::frame::COLOR_KEY,
        255,
        LWA_COLORKEY,
    )?;
    add_icon(main, app_icon)?;
    let mut warnings = Vec::new();
    let current = Shortcuts::load().unwrap_or_else(|e| {
        warnings.push(format!(
            "設定を読み込めないため、既定のキーを使います。\n{}",
            e.message()
        ));
        Shortcuts::default()
    });
    let bindings = Bindings::startup(current, |s| Registration::acquire(main, s));
    for s in current.configured() {
        if !bindings.registered(s) {
            warnings.push(format!("{s} を登録できません。"));
        }
    }
    if !warnings.is_empty() {
        warnings.push("通知領域から撮影するか、「ショートカット設定」で変更してください。".into());
    }
    let mut load_folder = |format: Format| {
        save_folder::load(format).unwrap_or_else(|e| {
            warnings.push(format!(
                "{} 保存の初期フォルダーを読み込めないため、Windows の既定の場所を使います。\n{}",
                format.label(),
                e.message()
            ));
            None
        })
    };
    let png_folder = load_folder(Format::Png);
    let mp4_folder = load_folder(Format::Mp4);
    let update_channel = Channel::load().unwrap_or_else(|e| {
        warnings.push(format!(
            "更新チャネルを読み込めないため、正式版だけを確認します。\n{}",
            e.message()
        ));
        Channel::default()
    });
    let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
    LIVE.with(|s| {
        *s.borrow_mut() = Some(Live {
            main,
            overlay: windows[0],
            peek: windows[1],
            window_overlay: windows[2],
            window_frame: windows[3],
            previous: HWND::default(),
            selection: None,
            window_picker: None,
            window_shot: None,
            app_icon,
            taskbar_created,
            saving: false,
            configuring: false,
            menu_open: false,
            recording: recording::Recording::default(),
            bindings,
            png_folder,
            mp4_folder,
            update_channel,
            update_check: None,
        })
    });
    if warnings.is_empty() {
        tip(
            main,
            &format!(
                "{}: 範囲をコピー　／　{}: 注釈付き撮影",
                current.quick, current.annotate
            ),
        );
    } else {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(warnings.join("\n")),
            w!("TSCS"),
            MB_ICONWARNING,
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
unsafe fn start(intent: Intent, kind: Kind, previous: HWND) -> Result<()> {
    let Some((main, overlay, peek, busy)) = with(|s| (s.main, s.overlay, s.peek, s.capture_busy()))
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
    if kind == Kind::Window {
        let result = window_picker::start(intent, previous);
        if result.is_err() {
            restore(previous);
        }
        return result;
    }
    if kind == Kind::Fullscreen {
        let target = targets::pick_monitor(main);
        restore(previous);
        let Some((target, work)) = target? else {
            return Ok(());
        };
        hide_peek(peek);
        DwmFlush()?;
        return capture_target(intent, target, work, previous, main, peek);
    }
    let (r, work) = capture::monitor_at_cursor()?;
    let (w, h) = capture::dimensions(r)?;
    hide_peek(peek);
    with(|s| {
        s.previous = previous;
        s.selection = Some(Selection {
            monitor: r,
            work,
            drag: Drag::new(w, h),
            intent,
        })
    });
    if let Err(e) = SetWindowPos(
        overlay,
        Some(HWND_TOPMOST),
        r.left,
        r.top,
        w as i32,
        h as i32,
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
    let _ = end_selection(None, focus);
}
unsafe fn show_editor(main: HWND, peek: HWND) {
    hide_peek(peek);
    let _ = ShowWindow(main, SW_RESTORE);
    let _ = SetForegroundWindow(main);
    redraw(main);
}
unsafe fn finish(p: (i32, i32)) -> Result<()> {
    end_selection(Some(p), true)
}
unsafe fn hide_selection_overlay(h: HWND) -> Result<()> {
    let _ = ShowWindow(h, SW_HIDE);
    // ShowWindow returns previous visibility, not a success flag.
    if IsWindowVisible(h).as_bool() {
        return Err(Error::new(E_FAIL, "選択画面を閉じられませんでした"));
    }
    Ok(())
}
unsafe fn end_selection(release: Option<(i32, i32)>, restore_on_cancel: bool) -> Result<()> {
    // Remove selection first so reentrant capture/focus notifications cannot finish it again.
    let Some(Some((mut s, h, prev, main, peek))) = with(|l| {
        l.selection
            .take()
            .map(|s| (s, l.overlay, l.previous, l.main, l.peek))
    }) else {
        return Ok(());
    };
    if GetCapture() == h {
        let _ = ReleaseCapture();
    }
    let captured =
        s.drag
            .finish_with_capture(release, || hide_selection_overlay(h), || DwmFlush(), Ok);
    let committed = match captured {
        Ok(Some(committed)) => committed,
        Ok(None) => {
            if restore_on_cancel {
                restore(prev);
            }
            return Ok(());
        }
        Err(e) => {
            restore(prev);
            return Err(e);
        }
    };
    capture_target(
        s.intent,
        Target::Screen(ScreenArea::rectangle(s.monitor, committed)),
        s.work,
        prev,
        main,
        peek,
    )
}

unsafe fn capture_target(
    intent: Intent,
    target: Target,
    work: RECT,
    previous: HWND,
    main: HWND,
    peek: HWND,
) -> Result<()> {
    match (intent, target) {
        (Intent::Record, _) => {
            restore(previous);
            recording::begin(main, target)
        }
        (Intent::Still(mode), Target::Screen(area)) => {
            finish_still(main, peek, previous, work, mode, capture::grab(area))
        }
        (Intent::Still(mode), Target::Window(window)) => {
            if SetTimer(Some(main), POLL_WINDOW_SHOT, 50, None) == 0 {
                return Err(Error::from_thread());
            }
            let task = std::thread::Builder::new()
                .name("tscs-window-shot".into())
                .spawn(move || capture::grab_window(window));
            match task {
                Ok(task) => {
                    with(|s| {
                        s.window_shot = Some(WindowShot {
                            task,
                            mode,
                            previous,
                            work,
                        })
                    });
                    Ok(())
                }
                Err(e) => {
                    let _ = KillTimer(Some(main), POLL_WINDOW_SHOT);
                    Err(Error::new(
                        E_FAIL,
                        format!("ウィンドウを撮影できませんでした。\n{e}"),
                    ))
                }
            }
        }
    }
}

unsafe fn poll_window_shot(main: HWND) {
    let Some((shot, peek)) = with(|s| {
        if !s
            .window_shot
            .as_ref()
            .is_some_and(|shot| shot.task.is_finished())
        {
            return None;
        }
        s.window_shot.take().map(|shot| (shot, s.peek))
    })
    .flatten() else {
        return;
    };
    let _ = KillTimer(Some(main), POLL_WINDOW_SHOT);
    let image = shot
        .task
        .join()
        .unwrap_or_else(|_| Err(Error::new(E_FAIL, "ウィンドウの撮影が中断されました")));
    if let Err(e) = finish_still(main, peek, shot.previous, shot.work, shot.mode, image) {
        error(main, e);
    }
}

unsafe fn finish_still(
    main: HWND,
    peek: HWND,
    previous: HWND,
    work: RECT,
    mode: Mode,
    image: Result<Pixels>,
) -> Result<()> {
    let image = match image {
        Ok(image) => Rc::new(image),
        Err(e) => {
            restore(previous);
            return Err(e);
        }
    };
    with(|s| s.previous = previous);
    set_capture(image.clone());
    if mode == Mode::Annotate {
        show_editor(main, peek)
    } else {
        match clipboard::copy(main, &image) {
            Ok(()) => {
                restore(previous);
                show_peek(peek, work)
            }
            Err(e) => {
                show_editor(main, peek);
                error(
                    main,
                    Error::new(
                        e.code(),
                        format!("コピーできませんでした。画像はエディターに残っています。\n{e}"),
                    ),
                );
            }
        }
    }
    Ok(())
}
pub unsafe fn copy_editor(h: HWND) {
    let Some(img) = state(|s| s.ui.flattened()) else {
        return;
    };
    match img.and_then(|image| clipboard::copy(h, &image)) {
        Ok(()) => {
            let _ = ShowWindow(h, SW_HIDE);
            if let Some(prev) = with(|s| s.previous) {
                restore(prev)
            }
        }
        Err(e) => error(h,Error::new(e.code(),format!("コピーできませんでした。注釈は保持されています。再試行するか PNG で保存してください。\n{e}"))),
    }
}
pub unsafe fn save_editor(h: HWND) {
    let Some(initial) = with(|s| {
        if s.saving || s.configuring {
            return None;
        }
        s.saving = true;
        Some(s.png_folder.clone())
    })
    .flatten() else {
        return;
    };
    let owner = IsWindowVisible(h).as_bool().then_some(h);
    let result = save_dialog::choose_png(owner, initial.as_deref()).and_then(|path| {
        save_selected(path, || {
            state(|s| s.ui.flattened())
                .ok_or_else(|| Error::new(E_FAIL, "保存する画像がありません"))?
        })
    });
    with(|s| s.saving = false);
    match result {
        Ok(true) => tip(h, "PNG を保存しました。"),
        Ok(false) => {}
        Err(e) => error(h, e),
    }
}
fn save_selected(
    path: Option<std::path::PathBuf>,
    render: impl FnOnce() -> Result<Rc<Pixels>>,
) -> Result<bool> {
    let Some(path) = path else { return Ok(false) };
    let image = render()?;
    png_file::save(&path, &image).map_err(|e| {
        Error::new(
            E_FAIL,
            format!(
                "{} に保存できませんでした。画像はエディターに残っています。\n{e}",
                path.display()
            ),
        )
    })?;
    Ok(true)
}
fn set_save_folder(format: Format, folder: Option<PathBuf>) -> Result<()> {
    save_folder::save(format, folder.as_deref()).map_err(|e| {
        Error::new(
            e.code(),
            format!(
                "{} 保存の初期フォルダー設定を変更できませんでした。\n{e}",
                format.label()
            ),
        )
    })?;
    with(|s| *s.folder(format) = folder);
    Ok(())
}

unsafe fn configure_save_folder(h: HWND, format: Format) -> Result<()> {
    let initial = with(|s| s.folder(format).clone()).flatten();
    if let Some(folder) = save_dialog::choose_folder(h, initial.as_deref(), format)? {
        set_save_folder(format, Some(folder))?;
        tip(
            h,
            &format!("{} 保存の初期フォルダーを設定しました。", format.label()),
        );
    }
    Ok(())
}

unsafe fn start_update_check(h: HWND, channel: Channel) -> Result<()> {
    if SetTimer(Some(h), POLL_UPDATE, 200, None) == 0 {
        return Err(Error::from_thread());
    }
    match std::thread::Builder::new().spawn(move || update::check(channel)) {
        Ok(task) => {
            with(|s| s.update_check = Some(task));
            tip(h, "更新を確認しています…");
            Ok(())
        }
        Err(e) => {
            let _ = KillTimer(Some(h), POLL_UPDATE);
            Err(Error::new(
                E_FAIL,
                format!("更新確認を開始できませんでした。\n{e}"),
            ))
        }
    }
}

unsafe fn poll_update_check(h: HWND) {
    // Do not interrupt a capture, menu, or save/configuration dialog with the result.
    if !GetCapture().is_invalid() {
        return;
    }
    let Some((channel, task)) = with(|s| {
        if s.capture_busy() || !s.update_check.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        s.configuring = true;
        s.update_check.take().map(|task| (s.update_channel, task))
    })
    .flatten() else {
        return;
    };
    let _ = KillTimer(Some(h), POLL_UPDATE);
    match task.join() {
        Ok(Ok(tag)) => {
            if let Err(e) = update::show_result(h, channel, tag.as_deref()) {
                error(h, e);
            }
        }
        Ok(Err(e)) => error(
            h,
            Error::new(e.code(), format!("更新を確認できませんでした。\n{e}")),
        ),
        Err(_) => error(h, Error::new(E_FAIL, "更新確認が予期せず中断されました。")),
    }
    with(|s| s.configuring = false);
}

unsafe fn append_update_channels(menu: HMENU, channel: Channel, enabled: bool) -> Result<()> {
    let submenu = CreatePopupMenu()?;
    let result = (|| -> Result<()> {
        for (id, option) in [
            (CHANNEL_STABLE, Channel::Stable),
            (CHANNEL_DEVELOPMENT, Channel::Development),
        ] {
            let mark = if channel == option {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            AppendMenuW(
                submenu,
                MF_STRING | mark,
                id,
                &HSTRING::from(option.label()),
            )?;
        }
        let flags = MF_POPUP | if enabled { MF_ENABLED } else { MF_GRAYED };
        AppendMenuW(menu, flags, submenu.0 as usize, w!("更新チャネル"))
    })();
    if result.is_err() {
        let _ = DestroyMenu(submenu);
    }
    result
}

unsafe fn track_menu(h: HWND, m: HMENU) -> Result<usize> {
    let mut p = POINT::default();
    GetCursorPos(&mut p)?;
    with(|s| s.menu_open = true);
    let _ = SetForegroundWindow(h);
    // Capture may follow immediately; avoid leaving a menu animation on the desktop.
    let choice = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NOANIMATION,
        p.x,
        p.y,
        None,
        h,
        None,
    )
    .0 as usize;
    with(|s| s.menu_open = false);
    let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
    Ok(choice)
}

unsafe fn menu(h: HWND) -> Result<()> {
    if with(|s| s.recording.active()) == Some(true) {
        return recording::menu(h);
    }
    let Some((quick, annotate, record, channel, checking)) = with(|s| {
        if s.capture_busy() {
            return None;
        }
        let keys = s.bindings.current;
        Some((
            s.bindings.label(keys.quick),
            s.bindings.label(keys.annotate),
            keys.record.map(|key| s.bindings.label(key)),
            s.update_channel,
            s.update_check.is_some(),
        ))
    })
    .flatten() else {
        return Ok(());
    };
    let previous = GetForegroundWindow();
    let m = CreatePopupMenu()?;
    let result = (|| -> Result<()> {
        targets::append(
            m,
            [
                format!("画像をコピー\t{quick}"),
                format!("注釈付き撮影\t{annotate}"),
                record.map_or_else(|| "録画".to_owned(), |key| format!("録画\t{key}")),
            ],
        )?;
        let has = state(|_| ()).is_some();
        AppendMenuW(
            m,
            if has { MF_STRING } else { MF_GRAYED },
            RECENT,
            w!("直前の画像を開く"),
        )?;
        AppendMenuW(
            m,
            if has { MF_STRING } else { MF_GRAYED },
            SAVE_RECENT,
            w!("直前の画像を PNG で保存…"),
        )?;
        AppendMenuW(m, MF_SEPARATOR, 0, None)?;
        AppendMenuW(m, MF_STRING, SETTINGS, w!("ショートカット設定…"))?;
        AppendMenuW(
            m,
            MF_STRING,
            SET_SAVE_FOLDER,
            w!("PNG 保存の初期フォルダーを設定…"),
        )?;
        AppendMenuW(
            m,
            MF_STRING,
            RESET_SAVE_FOLDER,
            w!("PNG 保存の初期フォルダーを解除"),
        )?;
        AppendMenuW(
            m,
            MF_STRING,
            SET_MP4_FOLDER,
            w!("MP4 保存の初期フォルダーを設定…"),
        )?;
        AppendMenuW(
            m,
            MF_STRING,
            RESET_MP4_FOLDER,
            w!("MP4 保存の初期フォルダーを解除"),
        )?;
        AppendMenuW(m, MF_SEPARATOR, 0, None)?;
        AppendMenuW(
            m,
            if checking { MF_GRAYED } else { MF_STRING },
            CHECK_UPDATE,
            if checking {
                w!("更新を確認中…")
            } else {
                w!("更新を確認…")
            },
        )?;
        append_update_channels(m, channel, !checking)?;
        AppendMenuW(m, MF_STRING, QUIT, w!("終了"))?;
        let choice = track_menu(h, m)?;
        if let Some((intent, kind)) = targets::decode(choice) {
            return start(intent, kind, previous);
        }
        match choice {
            RECENT => {
                if let Some(peek) = with(|s| {
                    s.previous = previous;
                    s.peek
                }) {
                    show_editor(h, peek)
                }
            }
            SAVE_RECENT if has => save_editor(h),
            SETTINGS | SET_SAVE_FOLDER | SET_MP4_FOLDER => {
                if let Some(peek) = with(|s| {
                    s.configuring = true;
                    s.peek
                }) {
                    hide_peek(peek);
                    let result = match choice {
                        SETTINGS => shortcut_dialog::show(h),
                        SET_MP4_FOLDER => configure_save_folder(h, Format::Mp4),
                        _ => configure_save_folder(h, Format::Png),
                    };
                    with(|s| s.configuring = false);
                    result?;
                }
            }
            RESET_SAVE_FOLDER => {
                set_save_folder(Format::Png, None)?;
                tip(h, "PNG 保存の初期フォルダーをピクチャに戻しました。");
            }
            RESET_MP4_FOLDER => {
                set_save_folder(Format::Mp4, None)?;
                tip(h, "MP4 保存の初期フォルダーをビデオに戻しました。");
            }
            CHECK_UPDATE if !checking => start_update_check(h, channel)?,
            CHANNEL_STABLE | CHANNEL_DEVELOPMENT if !checking => {
                let next = if choice == CHANNEL_STABLE {
                    Channel::Stable
                } else {
                    Channel::Development
                };
                next.save().map_err(|e| {
                    Error::new(
                        e.code(),
                        format!("更新チャネルを保存できませんでした。\n{e}"),
                    )
                })?;
                with(|s| s.update_channel = next);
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
    let restart = with(|s| s.taskbar_created).unwrap_or(0);
    if (msg == restart && restart != 0) || (msg == WM_TIMER && wp.0 == RETRY_TRAY) {
        if let Some(icon) = with(|s| s.app_icon) {
            if add_icon(h, icon).is_ok() {
                let _ = KillTimer(Some(h), RETRY_TRAY);
            } else {
                SetTimer(Some(h), RETRY_TRAY, 2000, None);
            }
        }
        return Some(LRESULT(0));
    }
    match msg {
        ALREADY_RUNNING => {
            if with(|s| s.recording.active()) != Some(true) {
                tip(h, "すでに通知領域で待機しています。");
            }
        }
        WM_TIMER if wp.0 == POLL_UPDATE => poll_update_check(h),
        WM_TIMER if wp.0 == POLL_WINDOW_SHOT => poll_window_shot(h),
        WM_TIMER if wp.0 == recording::POLL_RECORDING => recording::poll(h),
        WM_DISPLAYCHANGE if with(|s| s.recording.active()) == Some(true) => recording::stop(h),
        WM_HOTKEY => {
            let action = with(|s| s.bindings.action(wp.0)).flatten();
            let result = match action {
                Some(ShortcutAction::Still(mode)) => {
                    start(Intent::Still(mode), Kind::Rectangle, GetForegroundWindow())
                }
                Some(ShortcutAction::Record) => recording::shortcut(h, GetForegroundWindow()),
                None => Ok(()),
            };
            if let Err(e) = result {
                error(h, e);
            }
        }
        TRAY if matches!(lp.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => {
            let result = if with(|s| {
                s.window_picker
                    .as_ref()
                    .is_some_and(window_picker::Picker::paused)
            }) == Some(true)
            {
                window_picker::tray(h, lp.0 as u32 == WM_LBUTTONUP)
            } else {
                menu(h)
            };
            if let Err(e) = result {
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
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon(h));
            if let Some(windows) = with(|s| [s.window_frame, s.window_overlay, s.overlay, s.peek]) {
                for window in windows {
                    let _ = DestroyWindow(window);
                }
            }
            LIVE.with(|s| s.borrow_mut().take());
            return None;
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelling_save_does_not_render_or_write() {
        assert!(!save_selected(None, || panic!("unexpected render on cancel")).unwrap());
    }
    #[test]
    fn render_failure_preserves_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("capture.png");
        std::fs::write(&path, b"previous").unwrap();
        assert!(save_selected(Some(path.clone()), || Err(Error::new(E_FAIL, "test"))).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"previous");
    }
}
