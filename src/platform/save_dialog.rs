//! Windows Common Item Dialogs for PNG/MP4 saves and initial folder selection.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Error, Result, GUID, HSTRING},
    Win32::{
        Foundation::*,
        System::{Com::*, SystemInformation::GetLocalTime},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

// Keep the folder picker's Windows dialog history separate from PNG saves.
const FOLDER_PICKER_ID: GUID = GUID::from_u128(0x86bdfbe7_1f28_4647_a9b6_643bdb0248a5);

const RECORDING_PICKER_ID: GUID = GUID::from_u128(0x972b91d2_cae6_46f3_b67d_d61451d47cc5);
const VIDEO_FOLDER_PICKER_ID: GUID = GUID::from_u128(0x11a7eb1a_0992_434a_bf51_c23c62e538c8);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Mp4,
}
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Mp4 => "MP4",
        }
    }
    fn known_folder(self) -> GUID {
        match self {
            Self::Png => FOLDERID_Pictures,
            Self::Mp4 => FOLDERID_Videos,
        }
    }
}

pub fn choose_png(owner: Option<HWND>, initial: Option<&Path>) -> Result<Option<PathBuf>> {
    choose_save(owner, initial, Format::Png)
}

pub fn choose_recording(owner: HWND, initial: Option<&Path>) -> Result<Option<PathBuf>> {
    let Some(path) = choose_save(Some(owner), initial, Format::Mp4)? else {
        return Ok(None);
    };
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return Err(Error::new(
            E_INVALIDARG,
            "録画ファイルの拡張子は .mp4 にしてください。",
        ));
    }
    match path.try_exists() {
        Ok(false) => Ok(Some(path)),
        Ok(true) => Err(Error::new(
            E_FAIL,
            "録画は既存ファイルを上書きできません。別の名前を選んでください。",
        )),
        Err(e) => Err(Error::new(
            E_FAIL,
            format!("録画の保存先を確認できません: {e}"),
        )),
    }
}

fn choose_save(
    owner: Option<HWND>,
    initial: Option<&Path>,
    format: Format,
) -> Result<Option<PathBuf>> {
    let recording = format == Format::Mp4;
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        let (title, label, filter, extension, prefix) = if recording {
            dialog.SetClientGuid(&RECORDING_PICKER_ID)?;
            (
                w!("録画を MP4 で保存"),
                w!("MP4 動画"),
                w!("*.mp4"),
                w!("mp4"),
                "Recording",
            )
        } else {
            (
                w!("注釈済みの画像を PNG で保存"),
                w!("PNG 画像"),
                w!("*.png"),
                w!("png"),
                "Capture",
            )
        };
        let mut options = dialog.GetOptions()?
            | FOS_FORCEFILESYSTEM
            | FOS_STRICTFILETYPES
            | FOS_PATHMUSTEXIST
            | FOS_NOCHANGEDIR
            | FOS_DONTADDTORECENT;
        if recording {
            options &= !FOS_OVERWRITEPROMPT;
        } else {
            options |= FOS_OVERWRITEPROMPT;
        }
        dialog.SetOptions(options)?;
        dialog.SetTitle(title)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: label,
            pszSpec: filter,
        }])?;
        dialog.SetDefaultExtension(extension)?;
        let t = GetLocalTime();
        let name = format!(
            "{prefix}-{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        dialog.SetFileName(&HSTRING::from(name))?;
        set_initial_folder(&dialog, initial, || windows_folder(format));
        show_path(&dialog, owner)
    }
}

pub fn choose_folder(
    owner: HWND,
    initial: Option<&Path>,
    format: Format,
) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let (id, title) = match format {
            Format::Png => (FOLDER_PICKER_ID, w!("PNG 保存の初期フォルダーを選択")),
            Format::Mp4 => (VIDEO_FOLDER_PICKER_ID, w!("MP4 保存の初期フォルダーを選択")),
        };
        dialog.SetClientGuid(&id)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(title)?;
        dialog.SetOkButtonLabel(w!("このフォルダーを使う"))?;
        set_initial_folder(&dialog, initial, || windows_folder(format));
        show_path(&dialog, Some(owner))
    }
}

unsafe fn windows_folder(format: Format) -> Option<PathBuf> {
    // Query the user's current known folder, including OneDrive or other redirection.
    let path = SHGetKnownFolderPath(&format.known_folder(), KF_FLAG_DEFAULT, None).ok()?;
    let owned = PathBuf::from(OsString::from_wide(path.as_wide()));
    CoTaskMemFree(Some(path.0.cast()));
    Some(owned)
}

unsafe fn set_initial_folder(
    dialog: &IFileDialog,
    initial: Option<&Path>,
    fallback: impl FnOnce() -> Option<PathBuf>,
) {
    let set = |path: &Path| -> Result<()> {
        if !path.is_dir() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let folder = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &HSTRING::from(path.as_os_str()),
            None,
        )?;
        // SetFolder rather than SetDefaultFolder: the chosen setting (or known folder)
        // should take precedence over the last folder used in this dialog.
        dialog.SetFolder(&folder)
    };
    if !initial.is_some_and(|p| set(p).is_ok()) {
        if let Some(default) = fallback() {
            let _ = set(&default);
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
    fn save_dialog_prefers_configured_folder_then_default() -> Result<()> {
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

            set_initial_folder(&dialog, Some(&folder), || panic!("configured folder wins"));
            assert_eq!(
                current()?.canonicalize().unwrap(),
                folder.canonicalize().unwrap()
            );

            let missing = temp.path().join("missing");
            set_initial_folder(&dialog, Some(&missing), || Some(temp.path().to_owned()));
            assert_eq!(
                current()?.canonicalize().unwrap(),
                temp.path().canonicalize().unwrap()
            );

            let before = current()?;
            set_initial_folder(&dialog, Some(&missing), || None);
            assert_eq!(current()?, before);
        }
        Ok(())
    }
}
