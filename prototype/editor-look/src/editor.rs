use crate::gpu::{Box2, Pen, Point};
use crate::pixels::Pixels;
use std::rc::Rc;
use windows::core::Result;
const INK: u32 = 0x1c2632;
const MUTED: u32 = 0x576474;
const LINE: u32 = 0xdbe0e5;
const ACCENT: u32 = 0x0067b8;
const COLORS: [u32; 5] = [0xe25339, 0x0874c0, 0x268361, 0x8759b2, 0x242e3a];
const DOC: (f32, f32) = (640., 360.);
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
    source: Option<Rc<Pixels>>,
    tool: Tool,
    color: usize,
    width: usize,
    marks: Vec<Mark>,
    draft: Option<Mark>,
    pub hover: Option<Action>,
    pub focus: Option<Action>,
    pub original: bool,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            source: None,
            tool: Tool::Arrow,
            color: 0,
            width: 1,
            marks: vec![Mark {
                tool: Tool::Arrow,
                start: (403., 244.),
                end: (508., 203.),
                color: COLORS[0],
                width: 4.,
            }],
            draft: None,
            hover: None,
            focus: None,
            original: false,
        }
    }
}
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub side: f32,
    pub paper: Box2,
    pub buttons: Vec<(Action, Box2)>,
}
impl Layout {
    pub fn new(w: f32, h: f32) -> Self {
        Self::for_size(w, h, DOC)
    }
    fn for_size(w: f32, h: f32, doc: (f32, f32)) -> Self {
        let side = w - 228.;
        let zoom = ((side - 64.) / doc.0)
            .min((h - 170.) / doc.1)
            .min(1.5)
            .max(0.01);
        let paper = Box2(
            (side - doc.0 * zoom) / 2.,
            96. + (h - 140. - doc.1 * zoom) / 2.,
            doc.0 * zoom,
            doc.1 * zoom,
        );
        let mut buttons = vec![
            (Action::Tool(Tool::Arrow), Box2(72., 12., 83., 34.)),
            (Action::Tool(Tool::Frame), Box2(159., 12., 83., 34.)),
            (Action::Undo, Box2(258., 12., 112., 34.)),
            (Action::Compare, Box2(w - 138., 12., 118., 34.)),
        ];
        for i in 0..5 {
            buttons.push((
                Action::Color(i),
                Box2(side + 17. + i as f32 * 37., 160., 34., 36.),
            ));
        }
        for i in 0..3 {
            buttons.push((
                Action::Width(i),
                Box2(side + 20. + i as f32 * 62., 248., 57., 32.),
            ));
        }
        Self {
            w,
            h,
            side,
            paper,
            buttons,
        }
    }
    pub fn hit(&self, p: Point) -> Option<Action> {
        self.buttons.iter().find(|(_, r)| r.hit(p)).map(|(a, _)| *a)
    }
}
fn doc_point(paper: Box2, p: Point, doc: (f32, f32)) -> Point {
    (
        ((p.0 - paper.0) * doc.0 / paper.2).clamp(0., doc.0),
        ((p.1 - paper.1) * doc.1 / paper.3).clamp(0., doc.1),
    )
}
impl Editor {
    pub fn captured(image: Rc<Pixels>) -> Self {
        Self {
            source: Some(image),
            marks: Vec::new(),
            ..Self::default()
        }
    }
    pub fn image(&self) -> Option<Rc<Pixels>> {
        self.source.clone()
    }
    fn size(&self) -> (f32, f32) {
        self.source
            .as_ref()
            .map(|p| (p.w as f32, p.h as f32))
            .unwrap_or(DOC)
    }
    pub fn layout(&self, w: f32, h: f32) -> Layout {
        let mut l = Layout::for_size(w, h, self.size());
        if self.source.is_some() {
            l.buttons
                .push((Action::Copy, Box2(w - 279., 12., 132., 34.)));
        }
        l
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
    pub fn flattened(&self) -> Result<Pixels> {
        let (w, h) = self.size();
        crate::gpu::offscreen(w as u32, h as u32, |p| self.content(p, true, false))
    }
    fn content(&self, p: &mut Pen, marks: bool, draft: bool) -> Result<()> {
        if let Some(src) = &self.source {
            p.bitmap(src)?
        } else {
            document(p)?
        }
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
            Action::Copy => {}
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
    pub fn paint(&self, p: &mut Pen, l: &Layout, driver: &str) -> Result<()> {
        let (w, h, s) = (l.w, l.h, l.side);
        p.fill(Box2(0., 0., w, h), 0xeff2f5);
        p.fill(Box2(0., 0., w, 58.), 0xfafafa);
        p.fill(Box2(0., 57., w, 1.), LINE);
        p.text(Box2(20., 12., 52., 34.), "注釈", 14, true, INK)?;
        p.fill(Box2(249., 19., 1., 20.), LINE);
        p.fill(Box2(s, 58., w - s, h - 87.), 0xfbfcfd);
        p.fill(Box2(s, 58., 1., h - 87.), LINE);
        p.text(Box2(24., 69., 130., 25.), "プレビュー", 14, true, INK)?;
        let tag = if self.original {
            "元画像を表示中"
        } else if self.source.is_some() {
            "範囲キャプチャ"
        } else {
            "サンプル画像"
        };
        p.text(Box2(114., 69., 154., 25.), tag, 12, false, MUTED)?;
        self.paint_paper(p, l.paper)?;
        self.paint_custom_controls(p, l, driver)
    }
    pub fn mark_count(&self) -> usize {
        self.marks.len()
    }
    pub fn tool(&self) -> Tool {
        self.tool
    }
    pub fn paint_paper(&self, p: &mut Pen, b: Box2) -> Result<()> {
        for (off, c) in [(4., 0xe2e6eb), (2., 0xdce1e6)] {
            p.round(Box2(b.0 - 1., b.1 + off, b.2 + 2., b.3), 2., c)
        }
        let (w, h) = self.size();
        p.transform(b.2 / w, b.0, b.1);
        p.clip(Box2(0., 0., w, h));
        self.content(p, !self.original, true)?;
        p.unclip();
        p.transform(1., 0., 0.);
        Ok(())
    }
    fn paint_custom_controls(&self, p: &mut Pen, l: &Layout, driver: &str) -> Result<()> {
        let (w, h, s) = (l.w, l.h, l.side);
        p.text(Box2(s + 20., 74., 180., 32.), "ツールの設定", 18, true, INK)?;
        p.fill(Box2(s + 20., 119., 187., 1.), LINE);
        p.text(Box2(s + 20., 132., 180., 24.), "線の色", 14, true, INK)?;
        p.text(Box2(s + 20., 217., 180., 24.), "線の太さ", 14, true, INK)?;
        p.fill(Box2(s + 20., 306., 187., 1.), LINE);
        p.text(Box2(s + 20., 322., 184., 25.), "描き方", 13, true, INK)?;
        let hint = match self.tool {
            Tool::Arrow => "始点から先端までドラッグ。",
            Tool::Frame => "対角の角までドラッグ。",
        };
        p.text(Box2(s + 20., 352., 201., 24.), hint, 13, false, MUTED)?;
        p.text(
            Box2(s + 20., 378., 201., 24.),
            "Esc で描画をキャンセル。",
            13,
            false,
            MUTED,
        )?;
        for &(a, r) in &l.buttons {
            let hot = self.hover == Some(a);
            match a {
                Action::Tool(t) => {
                    let active = self.tool == t;
                    p.round(
                        r,
                        5.,
                        if active {
                            0xe2effa
                        } else if hot {
                            0xeaecef
                        } else {
                            0xfafafa
                        },
                    );
                    let x = r.0 + 14.;
                    let y = r.1 + 11.;
                    let c = if active { ACCENT } else { INK };
                    if t == Tool::Arrow {
                        arrow(p, (x, y + 11.), (x + 12., y), 1.7, c)
                    } else {
                        p.border(Box2(x, y, 13., 11.), 1.6, c)
                    }
                    p.text(
                        Box2(x + 21., r.1, 43., r.3),
                        if t == Tool::Arrow { "矢印" } else { "四角" },
                        14,
                        active,
                        c,
                    )?;
                    if active {
                        p.round(Box2(r.0 + 31., r.1 + r.3 - 3., 21., 2.5), 1., ACCENT)
                    }
                }
                Action::Undo => {
                    if hot {
                        p.round(r, 4., 0xeaecef)
                    }
                    let c = if self.marks.is_empty() {
                        0x9ca6b0
                    } else {
                        MUTED
                    };
                    let x = r.0 + 12.;
                    let y = r.1 + 17.;
                    p.line((x, y), (x + 12., y), 1.6, c);
                    p.line((x, y), (x + 4., y - 4.), 1.6, c);
                    p.line((x, y), (x + 4., y + 4.), 1.6, c);
                    p.text(Box2(x + 22., r.1, 82., r.3), "元に戻す", 13, false, c)?;
                }
                Action::Copy => {
                    p.round(r, 5., if hot { 0x005a9e } else { ACCENT });
                    p.text(
                        Box2(r.0 + 14., r.1, r.2 - 16., r.3),
                        "コピー  Ctrl+C",
                        14,
                        true,
                        0xffffff,
                    )?;
                }
                Action::Compare => {
                    p.round(r, 5., if hot { 0x005a9e } else { ACCENT });
                    p.border(Box2(r.0 + 13., r.1 + 12., 13., 10.), 1.3, 0xffffff);
                    p.line(
                        (r.0 + 19., r.1 + 12.),
                        (r.0 + 19., r.1 + 22.),
                        1.4,
                        0xffffff,
                    );
                    p.text(
                        Box2(r.0 + 33., r.1, 83., r.3),
                        if self.original {
                            "注釈に戻る"
                        } else {
                            "元画像と比較"
                        },
                        13,
                        true,
                        0xffffff,
                    )?;
                }
                Action::Color(i) => {
                    let center = (r.0 + r.2 / 2., r.1 + r.3 / 2.);
                    if self.color == i || hot {
                        p.dot(center, 15., if self.color == i { INK } else { LINE });
                        p.dot(center, 13.5, 0xffffff)
                    }
                    p.dot(center, 10.5, COLORS[i]);
                }
                Action::Width(i) => {
                    let selected = self.width == i;
                    p.round(r, 4., if selected { ACCENT } else { LINE });
                    p.round(
                        Box2(r.0 + 1., r.1 + 1., r.2 - 2., r.3 - 2.),
                        3.5,
                        if selected {
                            0xeaf4fc
                        } else if hot {
                            0xf2f5f8
                        } else {
                            0xffffff
                        },
                    );
                    let y = r.1 + 16.;
                    p.line(
                        (r.0 + 14., y),
                        (r.0 + r.2 - 14., y),
                        [2., 4., 7.][i],
                        if selected { ACCENT } else { MUTED },
                    );
                }
            }
        }
        if let Some((_, r)) = l.buttons.iter().find(|(a, _)| Some(*a) == self.focus) {
            p.border(Box2(r.0 - 2., r.1 - 2., r.2 + 4., r.3 + 4.), 1., INK);
        }
        p.fill(Box2(0., h - 30., w, 30.), 0xfafafa);
        p.fill(Box2(0., h - 30., w, 1.), LINE);
        p.dot((21., h - 14.), 3.5, 0x27875c);
        p.text(
            Box2(33., h - 29., 270., 28.),
            &self
                .source
                .as_ref()
                .map(|s| format!("キャプチャ  /  {} × {} px", s.w, s.h))
                .unwrap_or_else(|| "サンプル  /  640 × 360 px".into()),
            12,
            false,
            MUTED,
        )?;
        p.text(
            Box2(s + 20., h - 29., 193., 28.),
            &format!("{}   ·   注釈 {} 件", driver, self.marks.len()),
            12,
            false,
            MUTED,
        )?;
        Ok(())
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
// A synthetic screenshot: it contains no pixels or metadata from the user's desktop.
fn document(p: &mut Pen) -> Result<()> {
    p.fill(Box2(0., 0., 640., 360.), 0xffffff);
    p.fill(Box2(0., 0., 640., 123.), 0x193652);
    p.clip(Box2(390., 0., 250., 123.));
    for i in 0..16 {
        let x = 393. + i as f32 * 18.;
        p.line(
            (x + 100., -20.),
            (x - 42., 146.),
            if i % 4 == 0 { 8. } else { 1. },
            if i % 4 == 0 { 0x254764 } else { 0x36566d },
        )
    }
    p.unclip();
    p.round(Box2(27., 21., 4., 14.), 2., 0x7be0ca);
    p.text(
        Box2(40., 16., 345., 24.),
        "WORKSPACE   /   RELEASE NOTES",
        12,
        true,
        0xa4d9d5,
    )?;
    p.text(
        Box2(26., 46., 390., 47.),
        "リリース概要",
        30,
        true,
        0xffffff,
    )?;
    p.text(
        Box2(28., 91., 350., 22.),
        "Desktop team   ·   Sprint 04",
        13,
        false,
        0xc3d4e1,
    )?;
    p.text(
        Box2(28., 133., 420., 34.),
        "公開前のチェックリスト",
        17,
        true,
        INK,
    )?;
    p.text(Box2(525., 138., 90., 24.), "3  項目", 12, false, MUTED)?;
    for (i, (name, note, status)) in [
        ("変更内容の確認", "Release notes", "レビュー待ち"),
        ("動作テスト", "Windows build", "完了"),
        ("配布パッケージ", "Distribution", "完了"),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 176. + 55. * i as f32;
        let pending = i == 0;
        let c = if pending { 0xa56513 } else { 0x237663 };
        p.fill(Box2(28., y - 2., 584., 1.), 0xe7ebef);
        p.dot(
            (40., y + 24.),
            8.,
            if pending { 0xffe8b4 } else { 0xdbf1e9 },
        );
        p.dot((40., y + 24.), 3., c);
        p.text(Box2(60., y + 1., 300., 24.), name, 14, true, INK)?;
        p.text(Box2(60., y + 24., 260., 18.), note, 11, false, MUTED)?;
        p.round(
            Box2(519., y + 10., 93., 26.),
            12.,
            if pending { 0xffefcf } else { 0xe4f4ec },
        );
        p.text(
            Box2(519. + if pending { 12. } else { 32. }, y + 10., 86., 26.),
            status,
            12,
            true,
            c,
        )?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doc_space_survives_resize() {
        for (w, h) in [(850., 500.), (1300., 760.)] {
            let l = Layout::new(w, h);
            let r = l.paper;
            assert_eq!(
                doc_point(r, (r.0 + r.2 / 2., r.1 + r.3 / 2.), DOC),
                (320., 180.)
            );
        }
    }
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
        ui.activate(Action::Compare);
        let copy = ui.flattened().unwrap();
        assert_eq!(copy.size(), src.size());
        assert_eq!(&copy.bytes[..4], &[255; 4]);
        let i = (60 * 84 + 39) * 4;
        assert_eq!(&copy.bytes[i..i + 4], &[0x39, 0x53, 0xe2, 255]);
        assert_eq!(&src.bytes[i..i + 4], &[255; 4]);
        ui.activate(Action::Undo);
        assert_eq!(ui.flattened().unwrap().bytes(), src.bytes());
        unsafe {
            CoUninitialize();
        }
    }
    #[test]
    fn compare_preserves_marks() {
        let mut e = Editor::default();
        let l = Layout::new(1000., 620.);
        e.activate(Action::Compare);
        assert!(!e.start(l.paper, (l.paper.0 + 5., l.paper.1 + 5.)));
        assert_eq!(e.marks.len(), 1);
    }
}
