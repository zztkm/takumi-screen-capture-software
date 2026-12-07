//! Media Foundation H.264 sink writer. Resolve the optional Windows DLLs only when recording.
use super::{Clip, VideoSize};
use std::{ffi::c_void, path::Path, ptr};
use tempfile::TempPath;
use windows::{
    core::{w, Error, Interface, Result, HRESULT, HSTRING, PCSTR, PCWSTR},
    Win32::{Foundation::*, Media::MediaFoundation::*, System::LibraryLoader::*},
};

type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type CreateBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
type CreateWriter =
    unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;

struct Library(HMODULE);
impl Library {
    fn load(name: PCWSTR) -> Result<Self> {
        // Never search the working directory or PATH for Media Foundation DLLs.
        unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).map(Self) }
    }

    /// T must be the precise Windows ABI signature of the requested export.
    unsafe fn export<T: Copy>(&self, name: PCSTR) -> Result<T> {
        let address = GetProcAddress(self.0, name).ok_or_else(Error::from_thread)?;
        assert_eq!(size_of::<T>(), size_of_val(&address));
        Ok(std::mem::transmute_copy(&address))
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

struct MediaFoundation {
    shutdown: Shutdown,
    create_type: Create,
    create_sample: Create,
    create_buffer: CreateBuffer,
    create_writer: CreateWriter,
    _readwrite: Library,
    _platform: Library,
}
impl MediaFoundation {
    fn start() -> Result<Self> {
        let platform = Library::load(w!("mfplat.dll"))?;
        let readwrite = Library::load(w!("mfreadwrite.dll"))?;
        unsafe {
            let startup: Startup = platform.export(windows::core::s!("MFStartup"))?;
            let shutdown = platform.export(windows::core::s!("MFShutdown"))?;
            let create_type = platform.export(windows::core::s!("MFCreateMediaType"))?;
            let create_sample = platform.export(windows::core::s!("MFCreateSample"))?;
            let create_buffer = platform.export(windows::core::s!("MFCreateMemoryBuffer"))?;
            let create_writer = readwrite.export(windows::core::s!("MFCreateSinkWriterFromURL"))?;
            startup(MF_VERSION, MFSTARTUP_FULL).ok()?;
            Ok(Self {
                shutdown,
                create_type,
                create_sample,
                create_buffer,
                create_writer,
                _readwrite: readwrite,
                _platform: platform,
            })
        }
    }
}
impl Drop for MediaFoundation {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}

/// A successful COM out parameter transfers one reference to the caller.
unsafe fn create<T: Interface>(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T> {
    let mut raw = ptr::null_mut();
    call(&mut raw).ok()?;
    if raw.is_null() {
        return Err(Error::from_hresult(E_POINTER));
    }
    Ok(T::from_raw(raw))
}

pub(super) struct Encoder {
    // Drop the writer before the temporary path and MFStartup guard, even on error.
    writer: IMFSinkWriter,
    temporary: TempPath,
    mf: MediaFoundation,
    stream: u32,
    bytes_per_frame: usize,
}
impl Encoder {
    pub(super) fn open(dir: &Path, size: VideoSize) -> Result<Self> {
        let mf = MediaFoundation::start().map_err(|e| Error::new(e.code(), format!("Media Foundation を利用できません。Windows N では Media Feature Pack が必要です。\n{e}")))?;
        let temporary = tempfile::Builder::new()
            .prefix(".tscs-recording-")
            .suffix(".mp4")
            .tempfile_in(dir)
            .map_err(|e| Error::new(E_FAIL, format!("録画の一時ファイルを作成できません: {e}")))?
            .into_temp_path();
        let path = HSTRING::from(temporary.as_os_str());
        unsafe {
            let writer: IMFSinkWriter = create(|out| {
                (mf.create_writer)(PCWSTR(path.as_ptr()), ptr::null_mut(), ptr::null_mut(), out)
            })?;
            let video_type = |subtype: &windows::core::GUID| -> Result<IMFMediaType> {
                let ty: IMFMediaType = create(|out| (mf.create_type)(out))?;
                ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                ty.SetUINT64(
                    &MF_MT_FRAME_SIZE,
                    (u64::from(size.width) << 32) | u64::from(size.height),
                )?;
                ty.SetUINT64(&MF_MT_FRAME_RATE, (u64::from(super::FPS) << 32) | 1)?;
                ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
                ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                ty.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                ty.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                ty.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(ty)
            };
            let output = video_type(&MFVideoFormat_H264)?;
            let bitrate = (u64::from(size.width) * u64::from(size.height) * 4)
                .clamp(1_000_000, 12_000_000) as u32;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            let stream = writer.AddStream(&output)?;
            let input = video_type(&MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, size.width)?;
            writer.SetInputMediaType(stream, &input, None)?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                temporary,
                mf,
                stream,
                bytes_per_frame: size.nv12_len(),
            })
        }
    }

    pub(super) fn write(&self, nv12: &[u8], time: i64, duration: i64) -> Result<()> {
        if nv12.len() != self.bytes_per_frame || duration <= 0 {
            return Err(Error::new(
                E_INVALIDARG,
                "録画フレームの形式が正しくありません",
            ));
        }
        unsafe {
            let len = nv12.len() as u32;
            let buffer: IMFMediaBuffer = create(|out| (self.mf.create_buffer)(len, out))?;
            let mut dst = ptr::null_mut();
            let mut capacity = 0;
            buffer.Lock(&mut dst, Some(&mut capacity), None)?;
            if dst.is_null() || capacity < len {
                let _ = buffer.Unlock();
                return Err(Error::from_hresult(E_POINTER));
            }
            ptr::copy_nonoverlapping(nv12.as_ptr(), dst, nv12.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(len)?;
            let sample: IMFSample = create(|out| (self.mf.create_sample)(out))?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.writer.WriteSample(self.stream, &sample)
        }
    }

    pub(super) fn finish(self) -> Result<Clip> {
        unsafe {
            self.writer.Finalize()?;
        }
        Ok(Clip::new(self.release()))
    }

    pub(super) fn discard(self) -> Result<()> {
        Clip::new(self.release()).discard()
    }

    fn release(self) -> TempPath {
        let Self {
            writer,
            temporary,
            mf,
            ..
        } = self;
        drop(writer);
        drop(mf);
        temporary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::recording::{sample_time, Apartment, FPS};

    #[test]
    #[ignore = "requires a Media Foundation H.264 encoder"]
    fn encodes_one_second_of_synthetic_video() -> Result<()> {
        let _apartment = Apartment::new()?;
        let dir = tempfile::tempdir().unwrap();
        let size = VideoSize::new(129, 97)?;
        let encoder = Encoder::open(dir.path(), size)?;
        let mut frame = vec![128; size.nv12_len()];
        for n in 0..u64::from(FPS) {
            frame[..(size.width * size.height) as usize].fill(24 + n as u8 * 6);
            encoder.write(&frame, sample_time(n), sample_time(n + 1) - sample_time(n))?;
        }
        let clip = encoder.finish()?;
        let path = dir.path().join("録画 test.mp4");
        assert!(!path.exists());
        clip.save_on_worker(path.clone())?.join().unwrap()?;
        clip.discard()?;
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let data = std::fs::read(&path).unwrap();
        assert_eq!(&data[4..8], b"ftyp");
        for atom in [b"mdat", b"moov", b"avc1"] {
            assert!(
                data.windows(4).any(|bytes| bytes == atom),
                "missing {atom:?}"
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires a Media Foundation H.264 encoder that accepts 48×48 and 4K"]
    fn encodes_outside_the_original_recording_size_limits() -> Result<()> {
        let _apartment = Apartment::new()?;
        let dir = tempfile::tempdir().unwrap();
        for (width, height) in [(48, 48), (3840, 2160)] {
            let size = VideoSize::new(width, height)?;
            let encoder = Encoder::open(dir.path(), size)
                .map_err(|e| Error::new(e.code(), format!("{width} × {height}: {e}")))?;
            let mut frame = size.allocate_buffer()?;
            frame.fill(128);
            for n in 0..2 {
                encoder.write(&frame, sample_time(n), sample_time(n + 1) - sample_time(n))?;
            }
            encoder.finish()?.discard()?;
        }
        Ok(())
    }
}
