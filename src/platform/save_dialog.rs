//! Windows Common Item Dialog; cancellation is not a save error.
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::*,
        System::{Com::*, SystemInformation::GetLocalTime},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

pub fn choose_png(owner: Option<HWND>) -> Result<Option<PathBuf>> {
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
        match dialog.Show(owner) {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
            result => result?,
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let chosen = PathBuf::from(OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(chosen))
    }
}
