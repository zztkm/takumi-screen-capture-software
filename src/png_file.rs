//! Explicit save only. Keep the old destination intact until the entire PNG is on disk.
use crate::pixels::Pixels;
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

fn encode(out: impl Write, image: &Pixels) -> io::Result<()> {
    let (w, h) = image.size();
    let mut enc = png::Encoder::new(out, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut png = enc.write_header()?;
    {
        let mut stream = png.stream_writer()?;
        // Captures are opaque, top-down BGRA. Convert one scanline at a time.
        let mut rgb = Vec::with_capacity(w as usize * 3);
        for row in image.bytes().chunks_exact(w as usize * 4) {
            rgb.clear();
            for px in row.as_chunks::<4>().0 {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
            stream.write_all(&rgb)?;
        }
        stream.finish()?;
    }
    png.finish()?;
    Ok(())
}

fn replace_file(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".capture-studio-")
        .tempfile_in(parent)?;
    write(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn save(path: &Path, image: &Pixels) -> io::Result<()> {
    replace_file(path, |file| {
        let mut out = BufWriter::new(file);
        encode(&mut out, image)?;
        out.flush()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_replaces_file_and_preserves_colors_and_row_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("矢印.png");
        std::fs::write(&path, b"old").unwrap();
        let source = Pixels::new(
            2,
            2,
            vec![3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255],
        )
        .unwrap();
        save(&path, &source).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap()))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut buf).unwrap();
        assert_eq!(
            (frame.width, frame.height, frame.color_type),
            (2, 2, png::ColorType::Rgb)
        );
        assert_eq!(buf, (1..=12).collect::<Vec<_>>());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[cfg(windows)]
    #[test]
    fn locked_destination_survives_failed_replace_and_image_can_be_retried() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.png");
        std::fs::write(&path, b"original").unwrap();
        let image = Pixels::new(1, 1, vec![4, 5, 6, 255]).unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(save(&path, &image).is_err());
        drop(lock);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        save(&path, &image).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(File::open(path).unwrap()))
            .read_info()
            .unwrap();
        let mut rgb = [0; 3];
        reader.next_frame(&mut rgb).unwrap();
        assert_eq!(rgb, [6, 5, 4]);
    }

    #[test]
    fn failed_write_keeps_original_and_removes_partial_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.png");
        std::fs::write(&path, b"original").unwrap();
        let err = replace_file(&path, |f| {
            f.write_all(b"partial")?;
            Err(io::Error::other("simulated write failure"))
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
