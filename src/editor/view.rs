use super::*;
const INK: u32 = 0x1c2632;
const MUTED: u32 = 0x576474;
const LINE: u32 = 0xdbe0e5;
const ACCENT: u32 = 0x0067b8;
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub side: f32,
    pub paper: Box2,
    pub buttons: Vec<(Action, Box2)>,
}
impl Layout {
    pub(super) fn for_size(w: f32, h: f32, doc: (f32, f32)) -> Self {
        let side = w - 228.;
        let zoom = ((side - 64.) / doc.0)
            .min((h - 170.) / doc.1)
            .clamp(0.00001, 1.5);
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
            (Action::Compare, Box2(w - 407., 12., 118., 34.)),
            (Action::Save, Box2(w - 281., 12., 126., 34.)),
            (Action::Copy, Box2(w - 147., 12., 128., 34.)),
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
impl Editor {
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
        } else {
            "範囲キャプチャ"
        };
        p.text(Box2(114., 69., 154., 25.), tag, 12, false, MUTED)?;
        self.paint_paper(p, l.paper)?;
        self.paint_custom_controls(p, l, driver)
    }
    fn paint_paper(&self, p: &mut Pen, b: Box2) -> Result<()> {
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
                Action::Save => {
                    p.round(r, 5., if hot { 0xe0ebf5 } else { 0xeaf1f7 });
                    p.text(
                        Box2(r.0 + 12., r.1, r.2 - 16., r.3),
                        "PNG保存  Ctrl+S",
                        13,
                        true,
                        INK,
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
        let (width, height) = self.source.size();
        p.text(
            Box2(33., h - 29., 270., 28.),
            &format!("キャプチャ  /  {width} × {height} px"),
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
