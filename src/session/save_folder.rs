use super::SETTINGS_KEY;
use crate::platform::save_dialog::Format;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{Foundation::*, System::Registry::*},
};

const MAX_PATH_UNITS: usize = 32_768; // Includes the terminating NUL.

fn value(format: Format) -> PCWSTR {
    match format {
        Format::Png => w!("PngInitialFolder"),
        Format::Mp4 => w!("Mp4InitialFolder"),
    }
}

pub(super) fn load(format: Format) -> Result<Option<PathBuf>> {
    load_from(SETTINGS_KEY, format)
}

fn load_from(subkey: PCWSTR, format: Format) -> Result<Option<PathBuf>> {
    let mut data = vec![0u16; MAX_PATH_UNITS];
    let mut bytes = size_of_val(data.as_slice()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            value(format),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    status.ok()?;
    let raw = data
        .get(..bytes as usize / size_of::<u16>())
        .and_then(|s| s.strip_suffix(&[0]))
        .filter(|s| bytes.is_multiple_of(size_of::<u16>() as u32) && !s.contains(&0))
        .ok_or_else(invalid_path)?;
    let path = PathBuf::from(OsString::from_wide(raw));
    if !path.is_absolute() {
        return Err(invalid_path());
    }
    Ok(Some(path))
}

pub(super) fn save(format: Format, folder: Option<&Path>) -> Result<()> {
    save_to(SETTINGS_KEY, format, folder)
}

fn save_to(subkey: PCWSTR, format: Format, folder: Option<&Path>) -> Result<()> {
    let Some(folder) = folder else {
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, subkey, value(format)) };
        return match status {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
            status => status.ok(),
        };
    };

    let mut data: Vec<u16> = folder.as_os_str().encode_wide().collect();
    if !folder.is_absolute() || data.len() >= MAX_PATH_UNITS || data.contains(&0) {
        return Err(invalid_path());
    }
    data.push(0);
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            subkey,
            value(format),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            size_of_val(data.as_slice()) as u32,
        )
        .ok()
    }
}

fn invalid_path() -> Error {
    Error::new(E_INVALIDARG, "初期フォルダーのパスが正しくありません。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_settings_round_trip_and_can_be_cleared_independently() -> Result<()> {
        let key = windows::core::HSTRING::from(format!(
            "Software\\TSCS-Test-SaveFolder-{}",
            std::process::id()
        ));
        let key = PCWSTR(key.as_ptr());
        struct Cleanup(PCWSTR);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, self.0);
                }
            }
        }
        let _cleanup = Cleanup(key);

        use Format::{Mp4, Png};
        save_to(key, Png, None)?;
        assert_eq!(load_from(key, Png)?, None);
        assert_eq!(load_from(key, Mp4)?, None);
        let images = Path::new(r"C:\撮影 スクリーンショット📷\PNG");
        let videos = Path::new(r"D:\録画 ビデオ");
        save_to(key, Png, Some(images))?;
        save_to(key, Mp4, Some(videos))?;
        assert_eq!(load_from(key, Png)?.as_deref(), Some(images));
        assert_eq!(load_from(key, Mp4)?.as_deref(), Some(videos));
        assert!(save_to(key, Mp4, Some(Path::new("relative"))).is_err());
        assert_eq!(load_from(key, Mp4)?.as_deref(), Some(videos));
        save_to(key, Mp4, None)?;
        assert_eq!(load_from(key, Mp4)?, None);
        assert_eq!(load_from(key, Png)?.as_deref(), Some(images));
        Ok(())
    }
}
