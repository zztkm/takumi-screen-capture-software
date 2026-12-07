//! Owns a finalized recording until the user saves or discards it.
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};
use tempfile::TempPath;
use windows::{
    core::{Error, Result},
    Win32::Foundation::E_FAIL,
};

#[derive(Debug)]
pub struct Clip(TempPath);
impl Clip {
    pub(super) fn new(path: TempPath) -> Self {
        Self(path)
    }

    // The session keeps this Clip alive until the worker finishes, and can retry on failure.
    pub fn save_on_worker(&self, destination: PathBuf) -> Result<JoinHandle<Result<()>>> {
        let source = self.0.to_path_buf();
        thread::Builder::new().name("tscs-save-recording".into())
            .spawn(move || publish(&source, &destination).map_err(|e| {
                Error::new(E_FAIL, format!("{} に保存できませんでした。録画は残っています。保存先を選び直してください。\n{e}", destination.display()))
            }))
            .map_err(|e| Error::new(E_FAIL, format!("録画の保存を開始できませんでした。\n{e}")))
    }

    pub fn discard(self) -> Result<()> {
        let path = self.0.display().to_string();
        self.0.close().map_err(|e| {
            Error::new(
                E_FAIL,
                format!("録画の一時ファイルを削除できませんでした。\n{path}\n{e}"),
            )
        })
    }
}

fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    let dir = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // Stage in the destination directory: it may be on a different volume from the spool.
    let mut staged = tempfile::Builder::new()
        .prefix(".tscs-save-")
        .tempfile_in(dir)?;
    io::copy(&mut File::open(source)?, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    // Never replace a file, including one created after the save dialog closed.
    staged.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_save_keeps_the_clip_for_a_new_name_and_removes_staging() -> Result<()> {
        let spool = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let temporary = tempfile::NamedTempFile::new_in(spool.path())
            .unwrap()
            .into_temp_path();
        std::fs::write(&temporary, b"finished recording").unwrap();
        let existing = out.path().join("already exists.mp4");
        std::fs::write(&existing, b"existing file").unwrap();
        let clip = Clip::new(temporary);

        assert!(clip
            .save_on_worker(existing.clone())?
            .join()
            .unwrap()
            .is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"existing file");
        assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);
        assert_eq!(std::fs::read(&clip.0).unwrap(), b"finished recording");

        let chosen = out.path().join("録画 新しい名前.mp4");
        clip.save_on_worker(chosen.clone())?.join().unwrap()?;
        clip.discard()?;
        assert_eq!(std::fs::read(chosen).unwrap(), b"finished recording");
        assert_eq!(std::fs::read_dir(spool.path()).unwrap().count(), 0);
        Ok(())
    }
}
