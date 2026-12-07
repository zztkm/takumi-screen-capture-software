//! Active selection holds only geometry; pixels are read after a valid release.
use tscs::drag::Drag;
use windows::Win32::Foundation::RECT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    QuickCopy,
    Annotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Intent {
    Still(Mode),
    Record,
}

impl Intent {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Still(Mode::QuickCopy) => "範囲をコピー",
            Self::Still(Mode::Annotate) => "注釈付き撮影",
            Self::Record => "範囲録画",
        }
    }
}

pub(super) struct Selection {
    pub monitor: RECT,
    pub work: RECT,
    pub drag: Drag,
    pub intent: Intent,
}
