//! Windows Common Item Dialogs for PNG saves and initial folder selection.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Result, GUID, HSTRING},
    Win32::{
        Foundation::*,
        System::{Com::*, SystemInformation::GetLocalTime},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

// Keep the folder picker's Windows dialog history separate from PNG saves.
const FOLDER_PICKER_ID: GUID = GUID::from_u128(0x86bdfbe7_1f28_4647_a9b6_643bdb0248a5);

pub fn choose_png(owner: Option<HWND>, initial: Option<&Path>) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_STRICTFILETYPES
                | FOS_OVERWRITEPROMPT
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(w!("注釈済みの画像を PNG で保存"))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("PNG 画像"),
            pszSpec: w!("*.png"),
        }])?;
        dialog.SetDefaultExtension(w!("png"))?;
        let t = GetLocalTime();
        let name = format!(
            "Capture-{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        dialog.SetFileName(&HSTRING::from(name))?;
        set_initial_folder(&dialog, initial);
        show_path(&dialog, owner)
    }
}

pub fn choose_folder(owner: HWND, initial: Option<&Path>) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetClientGuid(&FOLDER_PICKER_ID)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(w!("PNG 保存の初期フォルダーを選択"))?;
        dialog.SetOkButtonLabel(w!("このフォルダーを使う"))?;
        set_initial_folder(&dialog, initial);
        show_path(&dialog, Some(owner))
    }
}

unsafe fn set_initial_folder(dialog: &IFileDialog, initial: Option<&Path>) {
    if let Some(path) = initial.filter(|p| p.is_dir()) {
        let folder =
            SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(path.as_os_str()), None);
        if let Ok(folder) = folder {
            // An explicit user setting takes precedence over the last used folder.
            // If it cannot be opened, leave the dialog's normal location in place.
            let _ = dialog.SetFolder(&folder);
        }
    }
}

unsafe fn show_path(dialog: &IFileDialog, owner: Option<HWND>) -> Result<Option<PathBuf>> {
    match dialog.Show(owner) {
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
        result => result?,
    }
    item_path(&dialog.GetResult()?).map(Some)
}

unsafe fn item_path(item: &IShellItem) -> Result<PathBuf> {
    let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
    let owned = PathBuf::from(OsString::from_wide(path.as_wide()));
    CoTaskMemFree(Some(path.0.cast()));
    Ok(owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_dialog_uses_configured_folder_and_ignores_missing_folder() -> Result<()> {
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }

        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("PNG 撮影");
        std::fs::create_dir(&folder).unwrap();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _com = Com;
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            let current = || item_path(&dialog.GetFolder()?);

            set_initial_folder(&dialog, Some(&folder));
            assert_eq!(
                current()?.canonicalize().unwrap(),
                folder.canonicalize().unwrap()
            );

            let before = current()?;
            set_initial_folder(&dialog, Some(&temp.path().join("missing")));
            assert_eq!(current()?, before);
        }
        Ok(())
    }
}
