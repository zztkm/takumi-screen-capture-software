//! The frozen desktop lives only until selection is committed or cancelled.
use crate::pixels::{Pixels, Region};
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    QuickCopy,
    Annotate,
}

pub(super) struct Selection {
    pub image: Pixels,
    pub start: Option<(i32, i32)>,
    pub pos: (i32, i32),
    pub mode: Mode,
}
impl Selection {
    pub fn region(&self, end: (i32, i32)) -> Option<Region> {
        let (w, h) = self.image.size();
        self.start
            .and_then(|start| Region::between(start, end, w, h))
    }
    pub fn complete(self, end: (i32, i32)) -> Result<Option<(Mode, Pixels)>> {
        self.region(end)
            .map(|r| self.image.crop(r).map(|img| (self.mode, img)))
            .transpose()
            .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn selection(start: Option<(i32, i32)>, mode: Mode) -> Selection {
        Selection {
            image: Pixels::new(8, 4, vec![0; 128]).unwrap(),
            start,
            pos: (0, 0),
            mode,
        }
    }
    #[test]
    fn cancelled_or_empty_selection_has_no_deliverable() {
        for start in [None, Some((4, 2))] {
            assert!(selection(start, Mode::QuickCopy)
                .complete((4, 2))
                .unwrap()
                .is_none());
        }
    }
    #[test]
    fn reverse_drag_clamps_to_monitor_and_preserves_delivery_mode() {
        for mode in [Mode::QuickCopy, Mode::Annotate] {
            let (route, img) = selection(Some((8, 3)), mode)
                .complete((-2, 1))
                .unwrap()
                .unwrap();
            assert_eq!(route, mode);
            assert_eq!(img.size(), (8, 2));
        }
    }
}
