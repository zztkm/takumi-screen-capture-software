//! Best-effort evidence that a Windows task switcher opened and then closed.
use super::trace;
use crate::session::with;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
    System::{Com::*, Threading::GetCurrentProcessId},
    UI::{Accessibility::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const SETTLE: Duration = Duration::from_millis(180);
const AUTO_LIMIT: Duration = Duration::from_secs(30);

pub(super) struct Pause {
    since: Instant,
    candidate: Option<(HWND, Instant)>,
}

impl Pause {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            since: now,
            candidate: None,
        }
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= AUTO_LIMIT
    }

    pub(super) fn ready(&mut self, now: Instant, foreground: Option<HWND>) -> bool {
        let Some(foreground) = foreground else {
            self.candidate = None;
            return false;
        };
        if let Some((last, since)) = self.candidate {
            if foreground == last {
                return !self.expired(now) && now.duration_since(since) >= SETTLE;
            }
        }
        self.candidate = Some((foreground, now));
        false
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AltTab {
    #[default]
    Idle,
    Open,
    Closed,
}

#[derive(Default)]
pub(super) struct Evidence {
    alt_tab: AltTab,
    surface: Option<HWND>,
    win_tab: Option<Instant>,
}

impl Evidence {
    pub(super) unsafe fn sample(&mut self, foreground: HWND) {
        self.note_chord();
        if is_switcher(
            foreground,
            self.win_tab
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2)),
        ) && self.surface != Some(foreground)
        {
            trace::event(format_args!("switcher surface recognized"));
            self.surface = Some(foreground);
        }
    }

    unsafe fn note_chord(&mut self) {
        if down(VK_TAB) && (down(VK_LWIN) || down(VK_RWIN)) {
            self.win_tab = Some(Instant::now());
        }
    }

    pub(super) fn alt_open(&self) -> bool {
        self.alt_tab == AltTab::Open
    }

    pub(super) unsafe fn block_reason(&self) -> Option<&'static str> {
        self.blocker(self.surface.is_some_and(|h| visible(h)))
    }

    fn blocker(&self, surface_visible: bool) -> Option<&'static str> {
        if self.alt_tab == AltTab::Open {
            Some("waiting for SWITCHEND")
        } else if surface_visible {
            Some("switcher surface still visible")
        } else if self.alt_tab != AltTab::Closed && self.surface.is_none() {
            Some("no confirmed switcher or completed switch notification")
        } else {
            None
        }
    }
}

pub(super) struct Watch(HWINEVENTHOOK);

impl Watch {
    pub(super) unsafe fn start() -> Self {
        // Out-of-context delivery stays on our GUI thread. No keyboard hook or new user shortcut.
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_SWITCHEND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        trace::event(format_args!(
            "WinEvent hook installed: {}",
            !hook.is_invalid()
        ));
        Self(hook)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

unsafe extern "system" fn on_event(
    hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if !matches!(
        event,
        EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_SWITCHSTART | EVENT_SYSTEM_SWITCHEND
    ) {
        return;
    }
    with(|live| {
        let Some(picker) = live.window_picker.as_mut() else {
            return;
        };
        if !picker.watch.as_ref().is_some_and(|watch| watch.0 == hook) {
            return;
        }
        match event {
            EVENT_SYSTEM_SWITCHSTART => {
                trace::event(format_args!("WinEvent SWITCHSTART"));
                picker.evidence.alt_tab = AltTab::Open;
            }
            EVENT_SYSTEM_SWITCHEND => {
                if picker.evidence.alt_open() {
                    trace::event(format_args!("WinEvent SWITCHEND"));
                    picker.evidence.alt_tab = AltTab::Closed;
                } else {
                    trace::event(format_args!(
                        "WinEvent SWITCHEND ignored: no preceding SWITCHSTART"
                    ));
                }
            }
            EVENT_SYSTEM_FOREGROUND => {
                trace::event(format_args!("WinEvent FOREGROUND"));
                picker.evidence.sample(hwnd);
            }
            _ => {}
        }
    });
}

unsafe fn is_switcher(h: HWND, recent_win_tab: bool) -> bool {
    let mut buf = [0; 64];
    let len = GetClassNameW(h, &mut buf) as usize;
    let class = &buf[..len];
    let matches = |name: &str| class.iter().copied().eq(name.encode_utf16());
    if matches("MultitaskingViewFrame") || matches("TaskSwitcherWnd") {
        return true;
    }
    let xaml_host = matches("XamlExplorerHostIslandWindow");
    let core_window = matches("Windows.UI.Core.CoreWindow");
    if !xaml_host && !core_window {
        return false;
    }
    // The generic Explorer hosts also serve other flyouts. Require extra evidence.
    let (mut process, mut shell) = (0, 0);
    GetWindowThreadProcessId(h, Some(&mut process));
    GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell));
    if shell == 0 || process != shell {
        return false;
    }
    let len = GetWindowTextW(h, &mut buf) as usize;
    (xaml_host && recent_win_tab)
        || ["Task View", "タスク ビュー", "タスクビュー"]
            .iter()
            .any(|title| buf[..len].iter().copied().eq(title.encode_utf16()))
}

unsafe fn visible(h: HWND) -> bool {
    if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
        return false;
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(
        h,
        DWMWA_CLOAKED,
        (&mut cloaked as *mut u32).cast(),
        size_of::<u32>() as u32,
    );
    cloaked == 0
}

pub(super) unsafe fn ordinary_foreground(h: HWND) -> bool {
    let mut process = 0;
    if GetWindowThreadProcessId(h, Some(&mut process)) == 0
        || process == GetCurrentProcessId()
        || h == GetShellWindow()
        || !visible(h)
        || is_switcher(h, false)
    {
        return false;
    }
    let style = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
    let mut title = [0; 2];
    !style.contains(WS_EX_TOOLWINDOW) && GetWindowTextW(h, &mut title) > 0
}

unsafe fn down(key: VIRTUAL_KEY) -> bool {
    GetAsyncKeyState(key.0 as i32) < 0
}

pub(super) unsafe fn input_released() -> bool {
    [
        VK_MENU, VK_LWIN, VK_RWIN, VK_TAB, VK_ESCAPE, VK_RETURN, VK_LBUTTON, VK_RBUTTON,
    ]
    .into_iter()
    .all(|key| !down(key))
}

pub(super) unsafe fn on_current_desktop(h: HWND) -> windows::core::Result<bool> {
    let manager: IVirtualDesktopManager =
        CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL)?;
    Ok(manager.IsWindowOnCurrentVirtualDesktop(h)?.as_bool())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_focus_changes_and_an_open_switcher_do_not_confirm_completion() {
        let mut evidence = Evidence::default();
        assert!(evidence.blocker(false).is_some());
        evidence.alt_tab = AltTab::Open;
        assert_eq!(evidence.blocker(false), Some("waiting for SWITCHEND"));
        evidence.alt_tab = AltTab::Closed;
        assert_eq!(evidence.blocker(false), None);
        evidence.alt_tab = AltTab::Idle;
        let mut window = 0u8;
        evidence.surface = Some(HWND(std::ptr::from_mut(&mut window).cast()));
        assert_eq!(
            evidence.blocker(true),
            Some("switcher surface still visible")
        );
        assert_eq!(evidence.blocker(false), None);
    }

    #[test]
    fn completion_needs_stable_foreground_and_can_return_to_the_same_app() {
        let now = Instant::now();
        let (mut first, mut second) = (0u8, 0u8);
        let app = Some(HWND(std::ptr::from_mut(&mut first).cast()));
        let other = Some(HWND(std::ptr::from_mut(&mut second).cast()));
        let mut gate = Pause::new(now);
        assert!(!gate.ready(now, None));
        assert!(!gate.ready(now, app));
        assert!(!gate.ready(now + SETTLE, other));
        assert!(!gate.ready(now + SETTLE * 2, None));
        assert!(!gate.ready(now + SETTLE * 3, app));
        assert!(gate.ready(now + SETTLE * 4, app));
        assert!(!gate.ready(now + AUTO_LIMIT, app));
    }
}
