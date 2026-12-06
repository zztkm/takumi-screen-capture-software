use super::{
    hotkeys::{key_name, keys, Registration, Shortcut, Shortcuts, MODIFIERS},
    with,
};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*},
};

// Resource and control IDs in assets/shortcuts.rc.
const DIALOG: usize = 200;
const QUICK: (i32, i32) = (201, 202);
const ANNOTATE: (i32, i32) = (203, 204);
const RESET: i32 = 205;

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
unsafe fn select(h: HWND, ids: (i32, i32), s: Shortcut) {
    for (id, index) in [
        (ids.0, MODIFIERS.iter().position(|&(m, _)| m == s.modifiers)),
        (ids.1, keys().position(|k| k == s.key)),
    ] {
        if let Some(i) = index {
            SendDlgItemMessageW(h, id, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
    }
}
unsafe fn fill(h: HWND, s: Shortcuts) -> Result<()> {
    for (ids, shortcut) in [(QUICK, s.quick), (ANNOTATE, s.annotate)] {
        for &(_, name) in MODIFIERS {
            add(h, ids.0, name)?;
        }
        for k in keys() {
            add(h, ids.1, &key_name(k))?;
        }
        select(h, ids, shortcut);
    }
    Ok(())
}
unsafe fn read(h: HWND, ids: (i32, i32)) -> Result<Shortcut> {
    let index = |id| SendDlgItemMessageW(h, id, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    match (MODIFIERS.get(index(ids.0)), keys().nth(index(ids.1))) {
        (Some(&(modifiers, _)), Some(key)) => Ok(Shortcut { modifiers, key }),
        _ => Err(Error::new(E_INVALIDARG, "修飾キーとキーを選んでください。")),
    }
}
unsafe fn save(h: HWND) -> Result<()> {
    let wanted = Shortcuts {
        quick: read(h, QUICK)?,
        annotate: read(h, ANNOTATE)?,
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
                select(h, QUICK, s.quick);
                select(h, ANNOTATE, s.annotate);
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
            select(h, QUICK, defaults.annotate);
            assert_eq!(read(h, QUICK)?, defaults.annotate);
            let mut name = [0; 32];
            let len = GetDlgItemTextW(h, QUICK.1, &mut name) as usize;
            assert_eq!(String::from_utf16_lossy(&name[..len]), "F8");
            SendMessageW(h, WM_COMMAND, Some(WPARAM(RESET as usize)), None);
            assert_eq!(read(h, QUICK)?, defaults.quick);
            DestroyWindow(h)?;
        }
        Ok(())
    }
}
