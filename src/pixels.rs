//! A top-down opaque BGRA image. Coordinates are always physical source pixels.
#[derive(Debug, PartialEq, Eq)]
pub struct PixelError(&'static str);

impl std::fmt::Display for PixelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for PixelError {}

#[cfg(windows)]
impl From<PixelError> for windows::core::Error {
    fn from(e: PixelError) -> Self {
        Self::new(windows::Win32::Foundation::E_INVALIDARG, e.0)
    }
}

type Result<T> = std::result::Result<T, PixelError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}
impl Region {
    /// Intersect the half-open rectangle between two drag endpoints with the canvas.
    /// Direction is irrelevant; a zero-width or zero-height intersection has no pixels.
    pub fn between(a: (i32, i32), b: (i32, i32), w: u32, h: u32) -> Option<Self> {
        let clip = |v: i32, limit| (v.max(0) as u32).min(limit);
        let x = clip(a.0.min(b.0), w);
        let y = clip(a.1.min(b.1), h);
        let right = clip(a.0.max(b.0), w);
        let bottom = clip(a.1.max(b.1), h);
        (right > x && bottom > y).then(|| Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }
}
pub struct Pixels {
    bytes: Vec<u8>,
    w: u32,
    h: u32,
}
impl Pixels {
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// Required BGRA byte length; reject empty images and allocations above 128 MiB.
    pub fn len_for(w: u32, h: u32) -> Result<usize> {
        let n = u64::from(w) * u64::from(h);
        if w == 0 || h == 0 || n > 128 * 1024 * 1024 / 4 {
            return Err(PixelError("画像サイズが対応範囲外です"));
        }
        Ok(n as usize * 4)
    }
    /// Take exactly `w * h` top-down BGRA pixels and normalize every alpha byte to 255.
    pub fn new(w: u32, h: u32, mut bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() != Self::len_for(w, h)? {
            return Err(PixelError("画像データのサイズが一致しません"));
        }
        for a in bytes[3..].iter_mut().step_by(4) {
            *a = 255;
        }
        Ok(Self { w, h, bytes })
    }
    /// Copy only this non-empty, fully contained region. Unlike `between`, never clip.
    pub fn crop(&self, r: Region) -> Result<Self> {
        if r.x.checked_add(r.w).is_none_or(|v| v > self.w)
            || r.y.checked_add(r.h).is_none_or(|v| v > self.h)
        {
            return Err(PixelError("範囲が画像の外です"));
        }
        let mut bytes = Vec::with_capacity(Self::len_for(r.w, r.h)?);
        for y in r.y..r.y + r.h {
            let p = ((y * self.w + r.x) * 4) as usize;
            bytes.extend_from_slice(&self.bytes[p..p + r.w as usize * 4]);
        }
        Ok(Self {
            w: r.w,
            h: r.h,
            bytes,
        })
    }
    /// Standard CF_DIB (not a BMP file): 40-byte header followed by bottom-up rows.
    pub fn dib(&self) -> Vec<u8> {
        let mut out = vec![0; 40];
        out[0..4].copy_from_slice(&40u32.to_le_bytes());
        out[4..8].copy_from_slice(&self.w.to_le_bytes());
        out[8..12].copy_from_slice(&self.h.to_le_bytes());
        out[12..14].copy_from_slice(&1u16.to_le_bytes());
        out[14..16].copy_from_slice(&32u16.to_le_bytes());
        out.reserve(self.bytes.len());
        for row in self.bytes.chunks_exact(self.w as usize * 4).rev() {
            out.extend_from_slice(row)
        }
        out
    }
}
#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_drag_clips_and_preserves_rows() {
        let p = Pixels::new(3, 2, (0..24).collect()).unwrap();
        let r = Region::between((9, 2), (1, -3), 3, 2).unwrap();
        let c = p.crop(r).unwrap();
        assert_eq!(c.size(), (2, 2));
        assert_eq!(&c.bytes[..4], &[4, 5, 6, 255]);
        let dib = c.dib();
        assert_eq!(&dib[40..44], &[16, 17, 18, 255]);
        assert_eq!(&dib[48..52], &[4, 5, 6, 255]);
        assert!(Region::between((1, 1), (1, 1), 3, 2).is_none());
    }
}
