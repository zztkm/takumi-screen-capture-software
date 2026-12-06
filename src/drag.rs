//! Platform-independent selection state. A preview rectangle is not a capture request.
use crate::pixels::Region;

type Point = (i32, i32);

pub struct Drag {
    size: (u32, u32),
    points: Option<(Point, Point)>,
}

/// A rectangle committed by a left-button release. Consumed by screen capture.
pub struct CaptureRegion(Region);

impl CaptureRegion {
    pub fn into_region(self) -> Region {
        self.0
    }
}

impl Drag {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            size: (w, h),
            points: None,
        }
    }

    pub fn begin(&mut self, p: Point) {
        self.points = Some((p, p));
    }

    pub fn move_to(&mut self, p: Point) -> bool {
        let Some((_, pos)) = &mut self.points else {
            return false;
        };
        std::mem::replace(pos, p) != p
    }

    pub fn preview(&self) -> Option<Region> {
        let (start, pos) = self.points?;
        self.region(start, pos)
    }

    /// Close the overlay even on cancellation. Read pixels only for a committed release,
    /// after both hiding the overlay and waiting for the compositor have succeeded.
    pub fn finish_with_capture<T, E>(
        &mut self,
        release: Option<Point>,
        hide: impl FnOnce() -> Result<(), E>,
        wait_for_frame: impl FnOnce() -> Result<(), E>,
        read: impl FnOnce(CaptureRegion) -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let committed = self.end(release);
        hide()?;
        let Some(committed) = committed else {
            return Ok(None);
        };
        wait_for_frame()?;
        read(committed).map(Some)
    }

    /// `None` means cancellation. A release uses its own coordinates, not the last move.
    fn end(&mut self, release: Option<Point>) -> Option<CaptureRegion> {
        let (start, _) = self.points.take()?;
        self.region(start, release?).map(CaptureRegion)
    }

    fn region(&self, start: Point, end: Point) -> Option<Region> {
        Region::between(start, end, self.size.0, self.size.1)
    }
}

#[cfg(kani)]
#[kani::proof]
fn only_valid_release_commits_once() {
    let (w, h): (u32, u32) = kani::any();
    let start: Option<Point> = kani::any();
    let release: Option<Point> = kani::any();
    let mut drag = Drag::new(w, h);
    if let Some(p) = start {
        drag.begin(p);
    }
    drag.move_to(kani::any());
    let capture = drag.end(release).map(CaptureRegion::into_region);
    let expected = start
        .zip(release)
        .and_then(|(a, b)| Region::between(a, b, w, h));
    assert_eq!(capture, expected);
    assert!(drag.preview().is_none());
    assert!(drag.end(Some(kani::any())).is_none());
}

#[cfg(kani)]
#[kani::proof]
fn read_requires_hidden_overlay() {
    #[derive(Debug, PartialEq, Eq)]
    enum Failure {
        Hide,
        Wait,
        Read,
    }

    let (w, h): (u32, u32) = kani::any();
    let start: Option<Point> = kani::any();
    let release: Option<Point> = kani::any();
    let (hide_ok, wait_ok, read_ok): (bool, bool, bool) = kani::any();
    let mut drag = Drag::new(w, h);
    if let Some(p) = start {
        drag.begin(p);
    }

    let expected_region = start
        .zip(release)
        .and_then(|(a, b)| Region::between(a, b, w, h));
    let step = std::cell::Cell::new(0u8);
    let outcome = drag.finish_with_capture(
        release,
        || {
            assert_eq!(step.replace(1), 0);
            hide_ok.then_some(()).ok_or(Failure::Hide)
        },
        || {
            assert_eq!(step.replace(2), 1);
            assert!(hide_ok && expected_region.is_some());
            wait_ok.then_some(()).ok_or(Failure::Wait)
        },
        |committed| {
            assert_eq!(step.replace(3), 2);
            assert!(wait_ok, "read after a failed compositor wait");
            let region = committed.into_region();
            assert_eq!(Some(region), expected_region);
            read_ok.then_some(region).ok_or(Failure::Read)
        },
    );

    let (last_step, expected) = match (hide_ok, expected_region, wait_ok, read_ok) {
        (false, ..) => (1, Err(Failure::Hide)),
        (true, None, ..) => (1, Ok(None)),
        (true, Some(_), false, _) => (2, Err(Failure::Wait)),
        (true, Some(_), true, false) => (3, Err(Failure::Read)),
        (true, Some(r), true, true) => (3, Ok(Some(r))),
    };
    assert_eq!(step.get(), last_step);
    assert_eq!(outcome, expected);

    // Even a failed finish consumes the drag; a late button-up cannot retry capture.
    let repeated: Result<Option<()>, Failure> = drag.finish_with_capture(
        Some(kani::any()),
        || Ok(()),
        || panic!("compositor wait after a finished drag"),
        |_| panic!("read after a finished drag"),
    );
    assert_eq!(repeated, Ok(None));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_compositor_wait_prevents_read_and_consumes_drag() {
        let mut drag = Drag::new(8, 4);
        drag.begin((0, 0));
        let hidden = std::cell::Cell::new(false);
        let outcome: Result<Option<()>, _> = drag.finish_with_capture(
            Some((8, 4)),
            || {
                hidden.set(true);
                Ok(())
            },
            || {
                assert!(hidden.get());
                Err("compositor wait failed")
            },
            |_| panic!("must not read pixels"),
        );
        assert_eq!(outcome, Err("compositor wait failed"));
        assert!(drag.end(Some((8, 4))).is_none());
    }

    #[test]
    fn cancelled_empty_or_unstarted_drag_never_commits() {
        let mut drag = Drag::new(8, 4);
        assert!(!drag.move_to((5, 2)));
        assert!(drag.end(Some((5, 2))).is_none());
        drag.begin((4, 1));
        assert!(drag.move_to((7, 3)));
        assert!(drag.preview().is_some());
        assert!(drag.end(None).is_none());
        assert!(drag.end(Some((7, 3))).is_none());
        drag.begin((4, 1));
        assert!(drag.end(Some((4, 3))).is_none()); // zero width
    }

    #[test]
    fn release_uses_its_own_position_and_clamps_to_the_monitor() {
        let mut drag = Drag::new(8, 4);
        drag.begin((8, 3));
        drag.move_to((6, 2));
        let preview = drag.preview().unwrap();
        let committed = drag.end(Some((-2, 1))).unwrap().into_region();
        assert_ne!(preview, committed);
        assert_eq!(
            committed,
            Region {
                x: 0,
                y: 1,
                w: 8,
                h: 2,
            }
        );
        assert!(drag.end(Some((-2, 1))).is_none());
    }
}
