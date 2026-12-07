//! A live overlay consumes clicks without sending them to the window being selected.
pub(super) mod frame;
mod switching;
mod trace;

use super::{
    capture_target, error, hide_selection_overlay,
    overlays::{hide_peek, label, point},
    restore, set_tooltip, track_menu, with, Intent,
};
use crate::{
    platform::capture::{self, Target, Window},
    redraw,
};
use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

use std::time::Instant;
use switching::{Evidence, Pause, Watch};

const HOVER_TIMER: usize = 1;
const AUTO_ESCAPE: i32 = 1;
pub(super) const PAUSED_TOOLTIP: &str = "TSCS  ·  ウィンドウ選択を一時停止中（左クリックで再開）";

#[derive(Clone, Copy)]
enum Input {
    Hover,
    Press,
    Release,
}

pub(super) struct Picker {
    intent: Intent,
    previous: HWND,
    desktop: RECT,
    monitors: Vec<RECT>,
    monitor: Option<RECT>,
    frame: Option<RECT>,
    pressed: Option<Window>,
    paused: Option<Pause>,
    watch: Option<Watch>,
    evidence: Evidence,
    foreground: HWND,
}

struct Update {
    monitor_changed: bool,
    frame_changed: bool,
    selected: Option<Window>,
}

impl Picker {
    fn new(intent: Intent, previous: HWND, monitors: Vec<RECT>) -> Self {
        Self {
            intent,
            previous,
            desktop: desktop_bounds(&monitors),
            monitors,
            monitor: None,
            frame: None,
            pressed: None,
            paused: None,
            watch: None,
            evidence: Evidence::default(),
            foreground: HWND::default(),
        }
    }

    pub(super) fn paused(&self) -> bool {
        self.paused.is_some()
    }

    fn update(&mut self, point: POINT, hit: Option<(Window, RECT)>, input: Input) -> Update {
        let monitor = self
            .monitors
            .iter()
            .copied()
            .find(|r| unsafe { PtInRect(r, point) }.as_bool());
        let frame = hit.map(|(_, bounds)| bounds);
        let monitor_changed = std::mem::replace(&mut self.monitor, monitor) != monitor;
        let frame_changed = std::mem::replace(&mut self.frame, frame) != frame;
        let window = hit.map(|(window, _)| window);
        let selected = match input {
            Input::Hover => None,
            Input::Press => {
                self.pressed = window;
                None
            }
            // Recheck at release: an overlapping or newly exposed window must not take the click.
            Input::Release => self
                .pressed
                .take()
                .filter(|&pressed| Some(pressed) == window),
        };
        Update {
            monitor_changed,
            frame_changed,
            selected,
        }
    }
}

fn desktop_bounds(monitors: &[RECT]) -> RECT {
    monitors
        .iter()
        .copied()
        .reduce(|a, b| RECT {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        })
        .unwrap_or_default()
}

pub(super) unsafe fn start(intent: Intent, previous: HWND) -> Result<()> {
    let Some((h, peek)) = with(|s| (s.window_overlay, s.peek)) else {
        return Ok(());
    };
    let monitors = capture::monitors()?
        .into_iter()
        .map(|m| m.rcMonitor)
        .collect();
    trace::event(format_args!("window selection started"));
    let mut picker = Picker::new(intent, previous, monitors);
    picker.watch = Some(Watch::start());
    picker.foreground = h;
    let desktop = picker.desktop;
    hide_peek(peek);
    with(|s| s.window_picker = Some(picker));
    let shown = present(h, desktop, None);
    if shown.is_err() {
        let _ = close(h, false);
    }
    shown
}

unsafe fn present(h: HWND, desktop: RECT, keep_foreground: Option<HWND>) -> Result<()> {
    let (w, height) = capture::dimensions(desktop)?;
    let mut flags = SWP_SHOWWINDOW;
    if keep_foreground.is_some() {
        // Auto-resume without stealing focus. Keep the existing Esc action available while shown.
        RegisterHotKey(Some(h), AUTO_ESCAPE, MOD_NOREPEAT, VK_ESCAPE.0 as u32).inspect_err(
            |e| {
                trace::event(format_args!("Esc registration failed: {:?}", e.code()));
            },
        )?;
        flags |= SWP_NOACTIVATE;
    }
    if SetTimer(Some(h), HOVER_TIMER, 32, None) == 0 {
        return Err(Error::from_thread());
    }
    SetWindowPos(
        h,
        Some(HWND_TOPMOST),
        desktop.left,
        desktop.top,
        w as i32,
        height as i32,
        flags,
    )?;
    if keep_foreground.is_none() {
        let _ = SetForegroundWindow(h);
    }
    if GetForegroundWindow() != keep_foreground.unwrap_or(h) {
        return Err(Error::new(
            E_FAIL,
            "ウィンドウ選択画面を有効にできませんでした",
        ));
    }
    if keep_foreground.is_none() {
        let _ = SetFocus(Some(h));
    }
    redraw(h);
    update(h, Input::Hover)
}

unsafe fn hide_layers(h: HWND, frame: HWND) -> Result<()> {
    let _ = UnregisterHotKey(Some(h), AUTO_ESCAPE);
    let frame_hidden = hide_selection_overlay(frame);
    let overlay_hidden = hide_selection_overlay(h);
    frame_hidden.and(overlay_hidden)
}

unsafe fn refresh_tooltip() {
    if let Some((main, text)) = with(|s| (s.main, s.tooltip())) {
        set_tooltip(main, text);
    }
}

unsafe fn close(h: HWND, restore_focus: bool) -> Result<Option<Picker>> {
    // Hiding can synchronously send WM_ACTIVATE; take the state before any Win32 calls.
    let Some((picker, frame)) =
        with(|s| s.window_picker.take().map(|p| (p, s.window_frame))).flatten()
    else {
        return Ok(None);
    };
    trace::event(format_args!(
        "window selection closed (paused: {})",
        picker.paused()
    ));
    let _ = KillTimer(Some(h), HOVER_TIMER);
    let hidden = hide_layers(h, frame);
    if restore_focus && !picker.paused() {
        restore(picker.previous);
    }
    if picker.paused() {
        refresh_tooltip();
    }
    hidden?;
    Ok(Some(picker))
}

unsafe fn pause(h: HWND, reason: &str) -> Result<()> {
    let foreground = GetForegroundWindow();
    let Some(frame) = with(|s| {
        let picker = s.window_picker.as_mut()?;
        if picker.paused() {
            return None;
        }
        picker.evidence.sample(foreground);
        picker.paused = Some(Pause::new(Instant::now()));
        picker.monitor = None;
        picker.frame = None;
        picker.pressed = None;
        Some(s.window_frame)
    })
    .flatten() else {
        return Ok(());
    };
    trace::event(format_args!("window selection paused: {reason}"));
    trace::gate(None);
    hide_layers(h, frame)?;
    refresh_tooltip();
    Ok(())
}

unsafe fn stop_auto(h: HWND) {
    let _ = KillTimer(Some(h), HOVER_TIMER);
    drop(with(|s| s.window_picker.as_mut()?.watch.take()).flatten());
}

unsafe fn resume(h: HWND, previous: HWND, automatic: bool) -> Result<()> {
    trace::event(format_args!("resume requested (automatic: {automatic})"));
    if !switching::on_current_desktop(h)? {
        trace::event(format_args!(
            "resume refused: overlay is not on the current virtual desktop"
        ));
        return Err(Error::new(
            E_FAIL,
            "元の仮想デスクトップに戻ってから、ウィンドウ選択を再開してください",
        ));
    }
    if automatic && (GetForegroundWindow() != previous || !switching::input_released()) {
        trace::event(format_args!("resume deferred: foreground or input changed"));
        return Ok(());
    }
    let watch = Watch::start();
    let Some((desktop, old_watch)) = with(|s| {
        let picker = s.window_picker.as_mut()?;
        picker.paused.take()?;
        picker.previous = previous;
        picker.foreground = if automatic { previous } else { h };
        picker.evidence = Evidence::default();
        Some((picker.desktop, picker.watch.replace(watch)))
    })
    .flatten() else {
        return Ok(());
    };
    drop(old_watch);
    if let Err(e) = present(h, desktop, automatic.then_some(previous)) {
        // If activation/input registration failed, leave a usable manual fallback, not a shield.
        pause(h, "present failed")?;
        stop_auto(h);
        return Err(e);
    }
    trace::event(format_args!(
        "window selection resumed (automatic: {automatic})"
    ));
    refresh_tooltip();
    Ok(())
}

unsafe fn poll(h: HWND) -> Result<()> {
    let foreground = GetForegroundWindow();
    let now = Instant::now();
    let Some((expected, paused, expired, alt_open, blocker, menu_open)) = with(|s| {
        let picker = s.window_picker.as_mut()?;
        picker.evidence.sample(foreground);
        Some((
            picker.foreground,
            picker.paused(),
            picker.paused.as_ref().is_some_and(|p| p.expired(now)),
            picker.evidence.alt_open(),
            picker
                .paused()
                .then(|| picker.evidence.block_reason())
                .flatten(),
            s.menu_open,
        ))
    })
    .flatten() else {
        return Ok(());
    };
    if !paused {
        return if alt_open {
            pause(h, "SWITCHSTART")
        } else if foreground != h && foreground != expected {
            pause(h, "foreground changed")
        } else {
            update(h, Input::Hover)
        };
    }
    if expired {
        trace::event(format_args!("auto-resume timed out"));
        stop_auto(h);
    } else {
        let blocker = blocker.or_else(|| {
            if menu_open {
                Some("tray menu open")
            } else if !switching::ordinary_foreground(foreground) {
                Some("foreground is not an ordinary window")
            } else if !switching::input_released() {
                Some("waiting for switch input release")
            } else {
                None
            }
        });
        let candidate = blocker.is_none().then_some(foreground);
        let ready = with(|s| {
            s.window_picker
                .as_mut()?
                .paused
                .as_mut()
                .map(|p| p.ready(now, candidate))
        })
        .flatten();
        let ready = ready == Some(true);
        trace::gate(Some(blocker.unwrap_or(if ready {
            "ready"
        } else {
            "waiting for stable foreground"
        })));
        if ready {
            if let Err(e) = resume(h, foreground, true) {
                trace::event(format_args!("auto-resume failed: {:?}", e.code()));
                stop_auto(h);
            }
        }
    }
    Ok(())
}

pub(super) unsafe fn tray(main: HWND, left: bool) -> Result<()> {
    let Some(h) = with(|s| s.window_overlay) else {
        return Ok(());
    };
    let previous = GetForegroundWindow();
    stop_auto(h);
    if left {
        return resume(h, previous, false);
    }
    let menu = CreatePopupMenu()?;
    let result = (|| {
        AppendMenuW(menu, MF_STRING, 1, w!("ウィンドウ選択を再開"))?;
        AppendMenuW(menu, MF_STRING, 2, w!("ウィンドウ選択を中止"))?;
        match track_menu(main, menu)? {
            1 => resume(h, previous, false),
            2 => close(h, false).map(|_| ()),
            _ => Ok(()),
        }
    })();
    let _ = DestroyMenu(menu);
    result
}

unsafe fn update(h: HWND, input: Input) -> Result<()> {
    let Some((expected, switching)) = with(|s| {
        let p = s.window_picker.as_ref().filter(|p| !p.paused())?;
        Some((p.foreground, p.evidence.alt_open()))
    })
    .flatten() else {
        return Ok(());
    };
    let foreground = GetForegroundWindow();
    if switching || (foreground != h && foreground != expected) {
        return pause(h, "foreground or switch changed before input");
    }
    let point = match input {
        Input::Hover => {
            let mut cursor = POINT::default();
            GetCursorPos(&mut cursor)?;
            cursor
        }
        // The pointer may already have moved by the time the button message is dispatched.
        Input::Press | Input::Release => {
            let (x, y) = point(LPARAM(GetMessagePos() as isize));
            POINT { x, y }
        }
    };
    let hit = capture::window_at(point)?;
    let Some((change, frame)) = with(|s| {
        let picker = s.window_picker.as_mut()?;
        Some((picker.update(point, hit, input), s.window_frame))
    })
    .flatten() else {
        return Ok(());
    };
    if let Some(window) = change.selected {
        if let Some(picker) = close(h, true)? {
            // Neither the selection frame nor the instructions may reach capture.
            DwmFlush()?;
            let work = window.work_area()?;
            if let Some((main, peek)) = with(|s| (s.main, s.peek)) {
                capture_target(
                    picker.intent,
                    Target::Window(window),
                    work,
                    picker.previous,
                    main,
                    peek,
                )?;
            }
        }
    } else {
        if change.frame_changed {
            frame::set_bounds(frame, hit.map(|(_, bounds)| bounds))?;
        }
        if change.monitor_changed {
            redraw(h);
        }
    }
    Ok(())
}

unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    with(|s| {
        let Some(picker) = &s.window_picker else {
            return;
        };
        FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0));
        if let Some(monitor) = picker.monitor {
            let width = (monitor.right - monitor.left).min(480);
            let left =
                monitor.left - picker.desktop.left + (monitor.right - monitor.left - width) / 2;
            let top = monitor.top - picker.desktop.top + 16;
            label(
                dc,
                RECT {
                    left,
                    top,
                    right: left + width,
                    bottom: top + 32,
                },
                "ウィンドウをクリックして確定  ·  Esc / 右クリックで中止",
            );
        }
    });
    let _ = EndPaint(h, &ps);
}

pub(super) unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let result = match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            paint(h);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == HOVER_TIMER => poll(h),
        WM_LBUTTONDOWN => update(h, Input::Press),
        WM_LBUTTONUP => update(h, Input::Release),
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => close(h, true).map(|_| ()),
        WM_HOTKEY if wp.0 == AUTO_ESCAPE as usize => {
            if with(|s| s.window_picker.as_ref().is_some_and(|p| !p.paused())) == Some(true) {
                close(h, true).map(|_| ())
            } else {
                Ok(())
            }
        }
        WM_RBUTTONUP | WM_CLOSE | WM_DISPLAYCHANGE => close(h, true).map(|_| ()),
        WM_CANCELMODE => pause(h, "WM_CANCELMODE"),
        WM_ACTIVATE if wp.0 & 0xffff == 0 => {
            // The new active HWND can be known before GetForegroundWindow reflects the change.
            with(|s| {
                if let Some(picker) = &mut s.window_picker {
                    picker.evidence.sample(HWND(lp.0 as *mut _));
                }
            });
            pause(h, "WM_ACTIVATE: inactive")
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    };
    if let Err(e) = result {
        let _ = close(h, true);
        if let Some(main) = with(|s| s.main) {
            error(main, e);
        }
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: RECT = RECT {
        left: -1920,
        top: -200,
        right: 0,
        bottom: 880,
    };
    const RIGHT: RECT = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    const POINT_ON_LEFT: POINT = POINT { x: -100, y: 50 };

    fn picker() -> Picker {
        Picker::new(Intent::Record, HWND::default(), vec![LEFT, RIGHT])
    }

    #[test]
    fn overlay_contains_both_monitors_and_hover_follows_the_pointer() {
        let mut picker = picker();
        assert_eq!(
            picker.desktop,
            RECT {
                left: -1920,
                top: -200,
                right: 2560,
                bottom: 1440
            }
        );
        assert!(
            picker
                .update(POINT_ON_LEFT, None, Input::Hover)
                .monitor_changed
        );
        assert_eq!(picker.monitor, Some(LEFT));
        assert!(
            !picker
                .update(POINT_ON_LEFT, None, Input::Hover)
                .monitor_changed
        );
        assert!(
            picker
                .update(POINT { x: 0, y: 50 }, None, Input::Hover)
                .monitor_changed
        );
        assert_eq!(picker.monitor, Some(RIGHT));
    }

    #[test]
    fn frame_follows_window_geometry_and_clears_over_an_empty_surface() {
        let mut picker = picker();
        let window = Window::fake(1);
        let moved = RECT { top: 0, ..LEFT };
        for (bounds, changed) in [
            (Some(LEFT), true),
            (Some(LEFT), false),
            (Some(moved), true),
            (None, true),
            (None, false),
        ] {
            let hit = bounds.map(|r| (window, r));
            let update = picker.update(POINT_ON_LEFT, hit, Input::Hover);
            assert_eq!(update.frame_changed, changed);
            assert_eq!(picker.frame, bounds);
            assert_eq!(update.selected, None);
        }
    }

    #[test]
    fn a_click_selects_only_the_window_pressed_and_released() {
        let mut picker = picker();
        let front = Window::fake(1);
        let front_hit = Some((front, LEFT));
        let back_hit = Some((Window::fake(2), LEFT));
        for (pressed, released, selected) in [
            (None, front_hit, None),
            (front_hit, back_hit, None),
            (front_hit, None, None),
            (front_hit, front_hit, Some(front)),
        ] {
            picker.update(POINT_ON_LEFT, pressed, Input::Press);
            assert_eq!(
                picker
                    .update(POINT_ON_LEFT, released, Input::Release)
                    .selected,
                selected
            );
        }
        assert_eq!(
            picker
                .update(POINT_ON_LEFT, front_hit, Input::Release)
                .selected,
            None
        );
    }
}
