mod view;
use crate::gpu::{Box2, Pen, Point};
use crate::pixels::Pixels;
use std::rc::Rc;
pub use view::Layout;
use windows::core::Result;
const COLORS: [u32; 5] = [0xe25339, 0x0874c0, 0x268361, 0x8759b2, 0x242e3a];
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Arrow,
    Frame,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Tool(Tool),
    Color(usize),
    Width(usize),
    Undo,
    Compare,
    Copy,
    Save,
}
#[derive(Clone, Copy)]
struct Mark {
    tool: Tool,
    start: Point,
    end: Point,
    color: u32,
    width: f32,
}
pub struct Editor {
    source: Rc<Pixels>,
    tool: Tool,
    color: usize,
    width: usize,
    marks: Vec<Mark>,
    draft: Option<Mark>,
    pub hover: Option<Action>,
    pub focus: Option<Action>,
    pub original: bool,
}
fn doc_point(paper: Box2, p: Point, doc: (f32, f32)) -> Point {
    (
        ((p.0 - paper.0) * doc.0 / paper.2).clamp(0., doc.0),
        ((p.1 - paper.1) * doc.1 / paper.3).clamp(0., doc.1),
    )
}
impl Editor {
    pub fn captured(source: Rc<Pixels>) -> Self {
        Self {
            source,
            tool: Tool::Arrow,
            color: 0,
            width: 1,
            marks: Vec::new(),
            draft: None,
            hover: None,
            focus: None,
            original: false,
        }
    }
    pub fn image(&self) -> Rc<Pixels> {
        self.source.clone()
    }
    fn size(&self) -> (f32, f32) {
        let (w, h) = self.source.size();
        (w as f32, h as f32)
    }
    pub fn layout(&self, w: f32, h: f32) -> Layout {
        Layout::for_size(w, h, self.size())
    }
    pub fn tab(&mut self, l: &Layout, back: bool) {
        let n = l.buttons.len();
        let i = l.buttons.iter().position(|(a, _)| Some(*a) == self.focus);
        let next = if back {
            (i.unwrap_or(0) + n - 1) % n
        } else {
            i.map_or(0, |i| (i + 1) % n)
        };
        self.focus = Some(l.buttons[next].0);
    }
    /// Both clipboard and PNG export use the same original-resolution, committed drawing.
    /// Compare mode and an unfinished drag affect only the preview.
    pub fn flattened(&self) -> Result<Rc<Pixels>> {
        if self.marks.is_empty() {
            return Ok(self.image());
        }
        let (w, h) = self.source.size();
        crate::gpu::offscreen(w, h, |p| self.content(p, true, false)).map(Rc::new)
    }
    fn content(&self, p: &mut Pen, marks: bool, draft: bool) -> Result<()> {
        p.bitmap(&self.source)?;
        if marks {
            for m in &self.marks {
                draw_mark(p, *m)
            }
            if draft {
                if let Some(m) = self.draft {
                    draw_mark(p, m)
                }
            }
        }
        Ok(())
    }
    pub fn activate(&mut self, a: Action) {
        match a {
            Action::Tool(t) => {
                self.tool = t;
                self.original = false
            }
            Action::Color(i) => self.color = i,
            Action::Width(i) => self.width = i,
            Action::Undo => {
                self.marks.pop();
                self.original = false
            }
            Action::Compare => self.original = !self.original,
            Action::Copy | Action::Save => {}
        };
        self.draft = None
    }
    pub fn start(&mut self, paper: Box2, p: Point) -> bool {
        if !self.original && paper.hit(p) {
            let a = doc_point(paper, p, self.size());
            self.draft = Some(Mark {
                start: a,
                end: a,
                tool: self.tool,
                color: COLORS[self.color],
                width: [2., 4., 7.][self.width],
            });
            true
        } else {
            false
        }
    }
    pub fn drag(&mut self, paper: Box2, p: Point) -> bool {
        let size = self.size();
        if let Some(m) = &mut self.draft {
            m.end = doc_point(paper, p, size);
            true
        } else {
            false
        }
    }
    pub fn finish(&mut self) {
        if let Some(m) = self.draft.take() {
            if (m.start.0 - m.end.0).hypot(m.start.1 - m.end.1) > 3. {
                self.marks.push(m)
            }
        }
    }
    pub fn cancel(&mut self) {
        self.draft = None
    }
}
fn arrow(p: &Pen, a: Point, b: Point, w: f32, c: u32) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let d = dx.hypot(dy);
    if d < 1. {
        return;
    }
    let (x, y) = (dx / d, dy / d);
    let head = (w * 3.2).max(5.).min(d * 0.65);
    p.line(a, b, w, c);
    for sign in [-1., 1.] {
        let e = (
            b.0 - head * x + sign * head * 0.54 * y,
            b.1 - head * y - sign * head * 0.54 * x,
        );
        p.line(b, e, w, c);
        p.dot(e, w / 2., c)
    }
    p.dot(b, w / 2., c);
    p.dot(a, w / 2., c)
}
fn draw_mark(p: &Pen, m: Mark) {
    let (a, b) = (m.start, m.end);
    match m.tool {
        Tool::Arrow => arrow(p, a, b, m.width, m.color),
        Tool::Frame => p.border(
            Box2(
                a.0.min(b.0),
                a.1.min(b.1),
                (a.0 - b.0).abs(),
                (a.1 - b.1).abs(),
            ),
            m.width,
            m.color,
        ),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_export_keeps_source_resolution_and_always_includes_committed_arrow() {
        use windows::Win32::System::Com::*;
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        // A deliberately non-16:9 synthetic source. No display or clipboard is accessed.
        let src = Rc::new(Pixels::new(84, 120, vec![255; 84 * 120 * 4]).unwrap());
        let mut ui = Editor::captured(src.clone());
        let paper = ui.layout(1020., 640.).paper;
        assert!((paper.2 / paper.3 - 84. / 120.).abs() < 0.001);
        let xy = |x: f32, y: f32| (paper.0 + paper.2 * x / 84., paper.1 + paper.3 * y / 120.);
        assert!(ui.start(paper, xy(12., 60.)));
        ui.drag(paper, xy(70., 60.));
        ui.finish();
        let committed = ui.flattened().unwrap();
        // Export during a second (unfinished) drag, not just a blank document.
        assert!(ui.start(paper, xy(8., 28.)));
        assert!(ui.drag(paper, xy(67., 28.)));
        assert_eq!(ui.flattened().unwrap().bytes(), committed.bytes());
        ui.cancel();
        ui.finish(); // a late button-up after capture was cancelled
        ui.activate(Action::Compare);
        let copy = ui.flattened().unwrap();
        assert_eq!(copy.size(), src.size());
        assert_eq!(copy.bytes(), committed.bytes());
        assert_eq!(&copy.bytes()[..4], &[255; 4]);
        let i = (60 * 84 + 39) * 4;
        assert_eq!(&copy.bytes()[i..i + 4], &[0x39, 0x53, 0xe2, 255]);
        assert_eq!(&src.bytes()[i..i + 4], &[255; 4]);
        ui.activate(Action::Undo);
        assert_eq!(ui.flattened().unwrap().bytes(), src.bytes());
        unsafe {
            CoUninitialize();
        }
    }
}
