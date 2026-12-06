//! Active selection holds only geometry; pixels are read after a valid release.
use capture_studio::drag::Drag;
use windows::Win32::Foundation::RECT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    QuickCopy,
    Annotate,
}

pub(super) struct Selection {
    pub monitor: RECT,
    pub work: RECT,
    pub drag: Drag,
    pub mode: Mode,
}
