use super::*;

// Any cell of any canvas: membership equals intersection of two half-open intervals.
#[kani::proof]
fn drag_membership() {
    let (a, b, w, h): ((i32, i32), (i32, i32), u32, u32) = kani::any();
    let (x, y): (u32, u32) = kani::any();
    let spans = |a: i32, b: i32, p: u32| {
        let p = i64::from(p);
        (i64::from(a)..i64::from(b)).contains(&p) || (i64::from(b)..i64::from(a)).contains(&p)
    };
    let wanted = x < w && y < h && spans(a.0, b.0, x) && spans(a.1, b.1, y);
    let selected = match Region::between(a, b, w, h) {
        None => false,
        Some(r) => {
            assert!(r.w > 0 && r.h > 0 && r.x + r.w <= w && r.y + r.h <= h);
            (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y)
        }
    };
    assert_eq!(wanted, selected);
}

#[kani::proof]
fn image_length() {
    let (w, h): (u32, u32) = kani::any();
    let pixels = u64::from(w) * u64::from(h);
    match Pixels::len_for(w, h) {
        Ok(n) => {
            assert!((1..=134_217_728).contains(&n));
            assert_eq!(n % 4, 0);
            assert_eq!((n / 4) as u64, pixels);
        }
        Err(_) => {
            assert!(pixels == 0 || pixels > 33_554_432);
        }
    }
}

// All rectangles, including wraparound attempts; only the source allocation is bounded.
#[kani::proof]
#[kani::unwind(8)]
fn crop_on_two_rows() {
    let raw: [u8; 24] = kani::any();
    let src = Pixels::new(3, 2, raw.to_vec()).unwrap();
    let (x, y, w, h) = kani::any();
    let valid =
        w != 0 && h != 0 && u64::from(x) + u64::from(w) <= 3 && u64::from(y) + u64::from(h) <= 2;
    let crop = src.crop(Region { x, y, w, h });
    assert_eq!(crop.is_ok(), valid);
    if let Ok(img) = crop {
        assert_eq!(img.size(), (w, h));
        assert_eq!(img.bytes().len(), (w * h * 4) as usize);
        let (i, j): (u32, u32) = kani::any();
        if i < w && j < h {
            let from = (4 * ((y + j) * 3 + x + i)) as usize;
            let to = (4 * (j * w + i)) as usize;
            assert_eq!(&img.bytes()[to..to + 3], &raw[from..from + 3]);
            assert!(img.bytes()[to + 3] == 255);
        }
    }
}
