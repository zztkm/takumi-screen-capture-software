use crate::pixels::Pixels;
use std::path::Path;
use windows::{
    core::{w, Error, Result, HSTRING},
    Graphics::Imaging::*,
    Storage::StorageFile,
    Win32::{System::WinRT::*, UI::WindowsAndMessaging::*},
};

// Keep normal phone photos at full resolution. Fit larger ones (e.g. 48 MP)
// into the existing Pixels allocation budget before requesting decoded bytes.
fn dimensions(w: u32, h: u32) -> Result<(u32, u32)> {
    if Pixels::len_for(w, h).is_ok() {
        return Ok((w, h));
    }
    if w == 0 || h == 0 {
        return Err(Error::new(
            windows::Win32::Foundation::E_INVALIDARG,
            "画像サイズが不正です",
        ));
    }
    let scale = |n| (u64::from(n) * 4096 / u64::from(w.max(h))).max(1) as u32;
    Ok((scale(w), scale(h)))
}

fn decode(path: &Path) -> Result<Pixels> {
    let path = std::path::absolute(path)?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let stream = file.OpenReadAsync()?.join()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let raw = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    let (w, h) = dimensions(raw.0, raw.1)?;
    let transform = BitmapTransform::new()?;
    if (w, h) != raw {
        transform.SetScaledWidth(w)?;
        transform.SetScaledHeight(h)?;
    }
    let rotated = decoder.OrientedPixelWidth()? != raw.0;
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Ignore,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .join()?
        .DetachPixelData()?;
    let (w, h) = if rotated { (h, w) } else { (w, h) };
    Ok(Pixels::new(w, h, data.to_vec())?)
}

pub unsafe fn copy(path: &Path) -> Result<()> {
    RoInitialize(RO_INIT_MULTITHREADED)?;
    let result = decode(path).and_then(|image| {
        // EmptyClipboard needs an owner even in this one-shot process.
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        let result = super::clipboard::copy(owner, &image);
        let _ = DestroyWindow(owner);
        result
    });
    RoUninitialize();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Windows HEIF and HEVC extensions"]
    fn heic_to_dib() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
        // Synthetic red/blue halves, with and without a clockwise quarter turn.
        for (name, w, h) in [("red-blue", 320, 160), ("rotated", 160, 320)] {
            let image = decode(Path::new(&format!("tests/fixtures/{name}.heic"))).unwrap();
            assert_eq!(image.size(), (w, h));
            let dib = image.dib();
            let pixel = |x, y| {
                let i = 40 + ((h - y - 1) * w + x) as usize * 4;
                &dib[i..i + 4]
            };
            assert!(matches!(
                pixel(w / 4, h / 4),
                [0..=50, 0..=50, 200..=255, 255]
            ));
            assert!(matches!(
                pixel(w * 3 / 4, h * 3 / 4),
                [200..=255, 0..=50, 0..=50, 255]
            ));
        }
        unsafe { RoUninitialize() };
    }

    #[test]
    fn photo_sizes() {
        assert_eq!(dimensions(4032, 3024).unwrap(), (4032, 3024));
        assert_eq!(dimensions(6048, 8064).unwrap(), (3072, 4096));
        assert!(dimensions(0, 1).is_err());
    }
}
