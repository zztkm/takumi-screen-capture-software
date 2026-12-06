use super::*;
use proptest::prelude::*;

fn spans(a: i32, b: i32, v: i32) -> bool {
    (a..b).contains(&v) || (b..a).contains(&v)
}

fn small_image() -> impl Strategy<Value = (u32, u32, Vec<u8>)> {
    (1..13u32, 1..11u32).prop_flat_map(|(w, h)| {
        let bytes = prop::collection::vec(any::<u8>(), (w * h * 4) as usize);
        (Just(w), Just(h), bytes)
    })
}

proptest! {
    #[test]
    fn selected_cells_match_drag(
        a in (-4..20, -4..20), b in (-4..20, -4..20), w in 0..16u32, h in 0..16u32,
    ) {
        let region = Region::between(a, b, w, h);
        let mut count = 0;
        for y in 0..h {
            for x in 0..w {
                let selected = spans(a.0, b.0, x as i32) && spans(a.1, b.1, y as i32);
                count += u32::from(selected);
                let inside = region.is_some_and(|r| {
                    (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y)
                });
                prop_assert_eq!(inside, selected);
            }
        }
        prop_assert_eq!(region.map(|r| r.w * r.h), (count != 0).then_some(count));
    }

    // An already-contained drag must not change even if the canvas is larger than i32::MAX.
    #[test]
    fn increasing_canvas_preserves_contained_drag(w in 1..=u32::MAX, h in 1..=u32::MAX) {
        let drag = Region::between((1, 0), (0, 1), w, h);
        prop_assert_eq!(drag, Some(Region { x: 0, y: 0, w: 1, h: 1 }));
    }

    #[test]
    fn crop_and_dib_preserve_every_selected_channel(
        (w, h, raw) in small_image(), a in (0..13u32, 0..11u32), b in (0..13u32, 0..11u32),
    ) {
        let img = Pixels::new(w, h, raw.clone()).unwrap();
        let xs = (a.0 % w, b.0 % w);
        let ys = (a.1 % h, b.1 % h);
        let (x, right) = (xs.0.min(xs.1), xs.0.max(xs.1) + 1);
        let (y, bottom) = (ys.0.min(ys.1), ys.0.max(ys.1) + 1);
        let r = Region { x, y, w: right - x, h: bottom - y };
        let crop = img.crop(r).unwrap();
        prop_assert_eq!(crop.size(), (r.w, r.h));

        // Independent oracle: visit every original cell, not offsets in the crop.
        let mut rows = Vec::new();
        for (iy, row) in raw.chunks_exact(4 * w as usize).enumerate() {
            if (y..bottom).contains(&(iy as u32)) {
                let mut kept = Vec::new();
                for (ix, px) in row.as_chunks::<4>().0.iter().enumerate() {
                    if (x..right).contains(&(ix as u32)) {
                        kept.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                }
                rows.push(kept);
            }
        }
        prop_assert_eq!(crop.bytes(), rows.concat());
        let dib = crop.dib();
        let mut header = [0; 40]; // BITMAPINFOHEADER, BI_RGB, positive (bottom-up) height
        header[0] = 40;
        header[4..8].copy_from_slice(&r.w.to_le_bytes());
        header[8..12].copy_from_slice(&r.h.to_le_bytes());
        header[12] = 1;
        header[14] = 32;
        prop_assert_eq!(&dib[..40], &header);
        rows.reverse();
        prop_assert_eq!(&dib[40..], rows.concat());
    }
}

#[test]
fn length_and_crop_reject_invalid_inputs_without_allocating_huge_images() {
    let limit = 1 << 25; // 128 MiB of BGRA pixels, inclusive
    for (w, h) in [
        (0, 1),
        (1, 0),
        (0, 0),
        (1, limit + 1),
        (limit + 1, 1),
        (u32::MAX, u32::MAX),
    ] {
        assert!(Pixels::len_for(w, h).is_err());
    }
    assert_eq!(Pixels::len_for(4096, 8192), Ok(128 << 20));
    for n in [0, 3, 5] {
        assert!(Pixels::new(1, 1, vec![0; n]).is_err());
    }
    let p = Pixels::new(3, 2, vec![0; 24]).unwrap();
    for (x, y, w, h) in [
        (0, 0, 0, 1),
        (0, 0, 1, 0),
        (2, 0, 2, 1),
        (1, 1, 2, 2),
        (u32::MAX, 0, 1, 1),
        (0, u32::MAX, 1, 1),
    ] {
        assert!(p.crop(Region { x, y, w, h }).is_err());
    }
}
