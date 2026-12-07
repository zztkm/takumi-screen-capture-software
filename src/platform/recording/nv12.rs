//! Convert top-down BGRA to tightly packed, BT.709 limited-range NV12.
use super::VideoSize;

pub(super) fn convert(
    bgra: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    size: VideoSize,
    output: &mut [u8],
) {
    let (w, h) = (size.width as usize, size.height as usize);
    let (luma, chroma) = output.split_at_mut(w * h);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let (mut red, mut green, mut blue) = (0, 0, 0);
            for row in y..y + 2 {
                for col in x..x + 2 {
                    let (r, g, b) = if col < width && row < height {
                        let start = row * stride + col * 4;
                        (
                            i32::from(bgra[start + 2]),
                            i32::from(bgra[start + 1]),
                            i32::from(bgra[start]),
                        )
                    } else {
                        (0, 0, 0)
                    };
                    luma[row * w + col] =
                        (16 + ((47 * r + 157 * g + 16 * b + 128) >> 8)).clamp(16, 235) as u8;
                    red += r;
                    green += g;
                    blue += b;
                }
            }
            let i = y / 2 * w + x;
            // The 2x2 block uses one U/V pair. Divide the sum of the four taps by 4 * 256.
            chroma[i] =
                (128 + ((-26 * red - 86 * green + 112 * blue + 512) >> 10)).clamp(16, 240) as u8;
            chroma[i + 1] =
                (128 + ((112 * red - 102 * green - 10 * blue + 512) >> 10)).clamp(16, 240) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_range_white_and_black() {
        let size = VideoSize::new(2, 2).unwrap();
        let mut nv12 = [0; 6];
        convert(&[255; 16], 8, 2, 2, size, &mut nv12);
        assert_eq!(nv12, [235, 235, 235, 235, 128, 128]);
        convert(&[0; 16], 8, 2, 2, size, &mut nv12);
        assert_eq!(nv12, [16, 16, 16, 16, 128, 128]);
    }

    #[test]
    fn odd_edges_are_black_and_dont_read_bgra_row_padding() {
        let size = VideoSize::new(1, 1).unwrap();
        let mut nv12 = [0; 6];
        convert(
            &[0, 0, 255, 0, 255, 255, 255, 255],
            8,
            1,
            1,
            size,
            &mut nv12,
        );
        assert_eq!(nv12, [63, 16, 16, 16, 122, 156]);
    }
}
