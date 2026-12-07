//! Tray choices for selecting a capture source, independent of how the result is used.
use super::{track_menu, Intent, Mode};
use crate::platform::capture::{self, ScreenArea, Target};
use windows::{
    core::{Result, HSTRING},
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Rectangle,
    Window,
    Fullscreen,
}
const FIRST: usize = 20;
const KINDS: [(Kind, &str); 3] = [
    (Kind::Rectangle, "矩形選択"),
    (Kind::Window, "ウィンドウ指定…"),
    (Kind::Fullscreen, "フルスクリーン"),
];
const INTENTS: [Intent; 3] = [
    Intent::Still(Mode::QuickCopy),
    Intent::Still(Mode::Annotate),
    Intent::Record,
];

fn command(intent: usize, kind: usize) -> usize {
    FIRST + intent * KINDS.len() + kind
}

pub(super) fn decode(id: usize) -> Option<(Intent, Kind)> {
    let index = id.checked_sub(FIRST)?;
    let intent = *INTENTS.get(index / KINDS.len())?;
    Some((intent, KINDS[index % KINDS.len()].0))
}

pub(super) unsafe fn append(menu: HMENU, labels: [String; INTENTS.len()]) -> Result<()> {
    for (intent, label) in labels.iter().enumerate() {
        let submenu = CreatePopupMenu()?;
        let result = (|| {
            for (index, (_, name)) in KINDS.iter().enumerate() {
                AppendMenuW(
                    submenu,
                    MF_STRING,
                    command(intent, index),
                    &HSTRING::from(*name),
                )?;
            }
            AppendMenuW(menu, MF_POPUP, submenu.0 as usize, &HSTRING::from(label))
        })();
        if result.is_err() {
            let _ = DestroyMenu(submenu);
            return result;
        }
    }
    Ok(())
}

unsafe fn choose<T>(owner: HWND, items: Vec<(T, String)>) -> Result<Option<T>> {
    let menu = CreatePopupMenu()?;
    let result = (|| {
        for (i, (_, label)) in items.iter().enumerate() {
            AppendMenuW(menu, MF_STRING, i + 1, &HSTRING::from(label))?;
        }
        let choice = track_menu(owner, menu)?;
        Ok(choice
            .checked_sub(1)
            .and_then(|i| items.into_iter().nth(i).map(|(target, _)| target)))
    })();
    let _ = DestroyMenu(menu);
    result
}

pub(super) unsafe fn pick_monitor(owner: HWND) -> Result<Option<(Target, RECT)>> {
    let monitors = capture::monitors()?;
    let info = if monitors.len() == 1 {
        monitors[0]
    } else {
        let items = monitors
            .into_iter()
            .map(|info| {
                let (w, h) = capture::dimensions(info.rcMonitor)?;
                let primary = if info.dwFlags & MONITORINFOF_PRIMARY != 0 {
                    "メイン"
                } else {
                    "モニター"
                };
                let label = format!(
                    "{primary}  {w} × {h} px  ({}, {})",
                    info.rcMonitor.left, info.rcMonitor.top
                );
                Ok((info, label))
            })
            .collect::<Result<Vec<_>>>()?;
        let Some(info) = choose(owner, items)? else {
            return Ok(None);
        };
        info
    };
    Ok(Some((
        Target::Screen(ScreenArea::fullscreen(info.rcMonitor)?),
        info.rcWork,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_commands_select_all_nine_combinations() {
        for (i, &intent) in INTENTS.iter().enumerate() {
            for (j, &(kind, _)) in KINDS.iter().enumerate() {
                assert_eq!(decode(command(i, j)), Some((intent, kind)));
            }
        }
        assert_eq!(decode(FIRST - 1), None);
        assert_eq!(decode(command(INTENTS.len(), 0)), None);
        assert_eq!(decode(0), None);
    }
}
