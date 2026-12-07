use super::SETTINGS_KEY;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{Foundation::*, System::Registry::*},
};

const VALUE: PCWSTR = w!("PngInitialFolder");
const MAX_PATH_UNITS: usize = 32_768; // Includes the terminating NUL.

pub(super) fn load() -> Result<Option<PathBuf>> {
    load_from(SETTINGS_KEY)
}

fn load_from(subkey: PCWSTR) -> Result<Option<PathBuf>> {
    let mut data = vec![0u16; MAX_PATH_UNITS];
    let mut bytes = size_of_val(data.as_slice()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            VALUE,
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

pub(super) fn save(folder: Option<&Path>) -> Result<()> {
    save_to(SETTINGS_KEY, folder)
}

fn save_to(subkey: PCWSTR, folder: Option<&Path>) -> Result<()> {
    let Some(folder) = folder else {
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, subkey, VALUE) };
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
            VALUE,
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
    fn folder_setting_round_trips_and_can_be_cleared() -> Result<()> {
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

        save_to(key, None)?;
        assert_eq!(load_from(key)?, None);
        let folder = Path::new(r"C:\撮影 スクリーンショット📷\PNG");
        save_to(key, Some(folder))?;
        assert_eq!(load_from(key)?.as_deref(), Some(folder));
        assert!(save_to(key, Some(Path::new("relative"))).is_err());
        assert_eq!(load_from(key)?.as_deref(), Some(folder));
        save_to(key, None)?;
        assert_eq!(load_from(key)?, None);
        Ok(())
    }
}
