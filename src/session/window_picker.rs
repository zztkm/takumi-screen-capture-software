//! A live overlay consumes clicks without sending them to the window being selected.
pub(super) mod frame;

use super::{
    capture_target, error, hide_selection_overlay,
    overlays::{hide_peek, label, point},
    restore, with, Intent,
};
use crate::{
    platform::capture::{self, Target, Window},
    redraw,
};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const HOVER_TIMER: usize = 1;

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
        }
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
    let picker = Picker::new(intent, previous, monitors);
    let desktop = picker.desktop;
    let (w, height) = capture::dimensions(desktop)?;
    hide_peek(peek);
    with(|s| s.window_picker = Some(picker));
    let shown = (|| {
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
            SWP_SHOWWINDOW,
        )?;
        let _ = SetForegroundWindow(h);
        if GetForegroundWindow() != h {
            return Err(Error::new(
                E_FAIL,
                "ウィンドウ選択画面を有効にできませんでした",
            ));
        }
        let _ = SetFocus(Some(h));
        redraw(h);
        update(h, Input::Hover)
    })();
    if shown.is_err() {
        let _ = close(h, false);
    }
    shown
}

unsafe fn close(h: HWND, restore_focus: bool) -> Result<Option<Picker>> {
    // Hiding can synchronously send WM_ACTIVATE; take the state before any Win32 calls.
    let Some((picker, frame)) =
        with(|s| s.window_picker.take().map(|p| (p, s.window_frame))).flatten()
    else {
        return Ok(None);
    };
    let _ = KillTimer(Some(h), HOVER_TIMER);
    let frame_hidden = hide_selection_overlay(frame);
    let overlay_hidden = hide_selection_overlay(h);
    if restore_focus {
        restore(picker.previous);
    }
    frame_hidden.and(overlay_hidden)?;
    Ok(Some(picker))
}

unsafe fn update(h: HWND, input: Input) -> Result<()> {
    if with(|s| s.window_picker.is_some()) != Some(true) {
        return Ok(());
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
        WM_TIMER if wp.0 == HOVER_TIMER => update(h, Input::Hover),
        WM_LBUTTONDOWN => update(h, Input::Press),
        WM_LBUTTONUP => update(h, Input::Release),
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => close(h, true).map(|_| ()),
        WM_RBUTTONUP | WM_CLOSE | WM_DISPLAYCHANGE => close(h, true).map(|_| ()),
        WM_CANCELMODE => close(h, false).map(|_| ()),
        WM_ACTIVATE if wp.0 & 0xffff == 0 => close(h, false).map(|_| ()),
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
