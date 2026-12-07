use super::{
    hotkeys::{key_name, keys, Registration, Shortcut, Shortcuts, MODIFIERS},
    with,
};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
    },
};

// Resource and control IDs in assets/shortcuts.rc.
const DIALOG: usize = 200;
const QUICK: (i32, i32) = (201, 202);
const ANNOTATE: (i32, i32) = (203, 204);
const RESET: i32 = 205;
const RECORD: (i32, i32) = (206, 207);

pub(super) unsafe fn show(owner: HWND) -> Result<()> {
    let instance = GetModuleHandleW(None)?.into();
    let result = DialogBoxParamW(
        Some(instance),
        PCWSTR(DIALOG as *const u16),
        Some(owner),
        Some(proc),
        LPARAM(0),
    );
    if result == -1 {
        return Err(Error::from_thread());
    }
    Ok(())
}
unsafe fn add(h: HWND, control: i32, name: &str) -> Result<()> {
    let name = HSTRING::from(name);
    if SendDlgItemMessageW(
        h,
        control,
        CB_ADDSTRING,
        WPARAM(0),
        LPARAM(name.as_ptr() as isize),
    )
    .0 < 0
    {
        return Err(Error::new(E_FAIL, "キーの一覧を表示できません。"));
    }
    Ok(())
}
unsafe fn index(h: HWND, id: i32) -> Option<usize> {
    usize::try_from(SendDlgItemMessageW(h, id, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0).ok()
}
unsafe fn update_record_modifiers(h: HWND) {
    if let Ok(control) = GetDlgItem(Some(h), RECORD.0) {
        let enabled = index(h, RECORD.1).is_some_and(|i| i != 0);
        let _ = EnableWindow(control, enabled);
    }
}
unsafe fn select(h: HWND, ids: (i32, i32), s: Option<Shortcut>) {
    let offset = usize::from(ids == RECORD);
    let modifier = s.map_or(Some(0), |s| {
        MODIFIERS.iter().position(|&(m, _)| m == s.modifiers)
    });
    let key = s.map_or(Some(0), |s| {
        keys().position(|k| k == s.key).map(|i| i + offset)
    });
    for (id, index) in [(ids.0, modifier), (ids.1, key)] {
        if let Some(i) = index {
            SendDlgItemMessageW(h, id, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
    }
    if ids == RECORD {
        update_record_modifiers(h);
    }
}
unsafe fn fill(h: HWND, s: Shortcuts) -> Result<()> {
    for (ids, shortcut) in [
        (QUICK, Some(s.quick)),
        (ANNOTATE, Some(s.annotate)),
        (RECORD, s.record),
    ] {
        for &(_, name) in MODIFIERS {
            add(h, ids.0, name)?;
        }
        if ids == RECORD {
            add(h, ids.1, "未設定")?;
        }
        for k in keys() {
            add(h, ids.1, &key_name(k))?;
        }
        select(h, ids, shortcut);
    }
    Ok(())
}
unsafe fn read_choice(h: HWND, ids: (i32, i32)) -> Result<Option<Shortcut>> {
    let key = index(h, ids.1);
    if ids == RECORD && key == Some(0) {
        return Ok(None);
    }
    let m = index(h, ids.0).and_then(|i| MODIFIERS.get(i));
    let k = key
        .and_then(|i| i.checked_sub(usize::from(ids == RECORD)))
        .and_then(|i| keys().nth(i));
    match (m, k) {
        (Some(&(modifiers, _)), Some(key)) => Ok(Some(Shortcut { modifiers, key })),
        _ => Err(Error::new(E_INVALIDARG, "修飾キーとキーを選んでください。")),
    }
}
unsafe fn read(h: HWND, ids: (i32, i32)) -> Result<Shortcut> {
    read_choice(h, ids)?.ok_or_else(|| Error::new(E_INVALIDARG, "修飾キーとキーを選んでください。"))
}
unsafe fn save(h: HWND) -> Result<()> {
    let wanted = Shortcuts {
        quick: read(h, QUICK)?,
        annotate: read(h, ANNOTATE)?,
        record: read_choice(h, RECORD)?,
    };
    with(|s| {
        s.bindings.apply(
            wanted,
            |key| Registration::acquire(s.main, key),
            Shortcuts::save,
        )
    })
    .ok_or_else(|| Error::new(E_FAIL, "撮影セッションがありません。"))?
}
unsafe fn warn(h: HWND, e: Error) {
    let _ = MessageBoxW(
        Some(h),
        &HSTRING::from(e.message()),
        w!("ショートカット設定"),
        MB_ICONWARNING,
    );
}
unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, _: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            let current = with(|s| s.bindings.current).unwrap_or_default();
            if let Err(e) = fill(h, current) {
                warn(h, e);
                let _ = EndDialog(h, 0);
            }
        }
        WM_COMMAND => match (wp.0 as u16) as i32 {
            n if n == IDOK.0 => match save(h) {
                Ok(()) => {
                    let _ = EndDialog(h, 1);
                }
                Err(e) => warn(h, e),
            },
            n if n == IDCANCEL.0 => {
                let _ = EndDialog(h, 0);
            }
            RESET => {
                let s = Shortcuts::default();
                select(h, QUICK, Some(s.quick));
                select(h, ANNOTATE, Some(s.annotate));
                select(h, RECORD, s.record);
            }
            n if n == RECORD.1 && (wp.0 >> 16) as u16 == CBN_SELCHANGE as u16 => {
                update_record_modifiers(h);
            }
            _ => return 0,
        },
        WM_CLOSE => {
            let _ = EndDialog(h, 0);
        }
        _ => return 0,
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    // Use the actual EXE resource, but do not show a window, register global
    // keys, or read/write the user's settings.
    #[test]
    fn dialog_choices_and_reset_match_the_displayed_keys() -> Result<()> {
        unsafe {
            let h = CreateDialogParamW(
                Some(GetModuleHandleW(None)?.into()),
                PCWSTR(DIALOG as *const u16),
                None,
                Some(proc),
                LPARAM(0),
            )?;
            let defaults = Shortcuts::default();
            assert_eq!(read(h, QUICK)?, defaults.quick);
            assert_eq!(read(h, ANNOTATE)?, defaults.annotate);
            assert_eq!(read_choice(h, RECORD)?, None);
            let record_modifiers = GetDlgItem(Some(h), RECORD.0)?;
            let enabled = || {
                windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(record_modifiers)
                    .as_bool()
            };
            assert!(!enabled());
            select(h, QUICK, Some(defaults.annotate));
            select(h, RECORD, Some(defaults.annotate));
            assert_eq!(read(h, QUICK)?, defaults.annotate);
            assert_eq!(read_choice(h, RECORD)?, Some(defaults.annotate));
            assert!(enabled());
            let mut name = [0; 32];
            let len = GetDlgItemTextW(h, QUICK.1, &mut name) as usize;
            assert_eq!(String::from_utf16_lossy(&name[..len]), "F8");
            SendMessageW(h, WM_COMMAND, Some(WPARAM(RESET as usize)), None);
            assert_eq!(read(h, QUICK)?, defaults.quick);
            assert_eq!(read_choice(h, RECORD)?, None);
            assert!(!enabled());
            DestroyWindow(h)?;
        }
        Ok(())
    }
}
