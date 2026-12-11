//! `Components/EmberIcon.swift` — 20 hand-drawn line icons on a 24×24 grid (not SF Symbols).

use ember_ui::prelude::*;

use crate::tokens::EmberColor;

/// `EmberIcon.Glyph`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Search,
    Home,
    Settings,
    Globe,
    Mic,
    Pause,
    Play,
    Download,
    Check,
    Close,
    ChevronRight,
    Trash,
    Sparkle,
    Lock,
    Bolt,
    File,
    ArrowRight,
    Waves,
    Copy,
    Minus,
}

impl Glyph {
    pub const ALL: [Glyph; 20] = [
        Glyph::Search,
        Glyph::Home,
        Glyph::Settings,
        Glyph::Globe,
        Glyph::Mic,
        Glyph::Pause,
        Glyph::Play,
        Glyph::Download,
        Glyph::Check,
        Glyph::Close,
        Glyph::ChevronRight,
        Glyph::Trash,
        Glyph::Sparkle,
        Glyph::Lock,
        Glyph::Bolt,
        Glyph::File,
        Glyph::ArrowRight,
        Glyph::Waves,
        Glyph::Copy,
        Glyph::Minus,
    ];
}

/// One drawing op in 24×24 viewBox units.
#[derive(Clone, Debug, PartialEq)]
pub enum IconOp {
    /// Stroked with `lineWidth·s`, round cap + join.
    Stroke(PathData),
    /// Filled (non-zero).
    Fill(PathData),
}

fn line(pts: &[(f64, f64)]) -> IconOp {
    let mut p = PathData::new();
    p.add_lines(pts);
    IconOp::Stroke(p)
}

fn ellipse(x: f64, y: f64, w: f64, h: f64) -> IconOp {
    let mut p = PathData::new();
    p.add_ellipse(Rect::new(x, y, w, h));
    IconOp::Stroke(p)
}

fn dot(cx: f64, cy: f64, r: f64) -> IconOp {
    let mut p = PathData::new();
    p.add_ellipse(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0));
    IconOp::Fill(p)
}

fn rrect(x: f64, y: f64, w: f64, h: f64, r: f64) -> PathData {
    let mut p = PathData::new();
    p.add_rounded_rect(Rect::new(x, y, w, h), r, CornerStyle::Continuous);
    p
}

fn polygon(pts: &[(f64, f64)]) -> IconOp {
    let mut p = PathData::new();
    p.add_lines(pts);
    p.close();
    IconOp::Fill(p)
}

fn arc(r: f64, start: f64, end: f64) -> IconOp {
    let mut p = PathData::new();
    p.add_arc(Point::new(12.0, 12.0), r, start, end, false);
    IconOp::Stroke(p)
}

/// The exact geometry of `glyph` (EmberIcon.swift:52-187).
pub fn glyph_ops(glyph: Glyph) -> Vec<IconOp> {
    match glyph {
        Glyph::Search => vec![ellipse(4.0, 4.0, 14.0, 14.0), line(&[(16.5, 16.5), (21.0, 21.0)])],
        Glyph::Home => vec![
            line(&[(3.0, 10.5), (12.0, 3.0), (21.0, 10.5)]),
            line(&[(5.0, 9.5), (5.0, 21.0), (19.0, 21.0), (19.0, 9.5)]),
        ],
        Glyph::Settings => vec![
            line(&[(4.0, 8.0), (20.0, 8.0)]),
            line(&[(4.0, 16.0), (20.0, 16.0)]),
            dot(9.0, 8.0, 2.3),
            dot(15.0, 16.0, 2.3),
        ],
        Glyph::Globe => vec![
            ellipse(3.0, 3.0, 18.0, 18.0),
            line(&[(3.0, 12.0), (21.0, 12.0)]),
            ellipse(8.0, 3.0, 8.0, 18.0),
        ],
        Glyph::Mic => {
            let mut cup = PathData::new();
            cup.move_to(5.0, 11.0);
            cup.line_to(5.0, 12.0);
            cup.quad_to(19.0, 12.0, 12.0, 20.5);
            cup.line_to(19.0, 11.0);
            vec![
                IconOp::Stroke(rrect(9.0, 2.0, 6.0, 11.0, 3.0)),
                IconOp::Stroke(cup),
                line(&[(12.0, 18.5), (12.0, 22.0)]),
                line(&[(8.5, 22.0), (15.5, 22.0)]),
            ]
        }
        Glyph::Pause => {
            vec![IconOp::Fill(rrect(7.5, 5.0, 3.4, 14.0, 1.5)), IconOp::Fill(rrect(13.1, 5.0, 3.4, 14.0, 1.5))]
        }
        Glyph::Play => vec![polygon(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0)])],
        Glyph::Download => vec![
            line(&[(12.0, 3.0), (12.0, 15.0)]),
            line(&[(7.0, 11.0), (12.0, 16.0), (17.0, 11.0)]),
            line(&[(4.0, 20.0), (20.0, 20.0)]),
        ],
        Glyph::Check => vec![line(&[(5.0, 12.0), (10.0, 17.0), (20.0, 6.0)])],
        Glyph::Close => vec![line(&[(6.0, 6.0), (18.0, 18.0)]), line(&[(18.0, 6.0), (6.0, 18.0)])],
        Glyph::Minus => vec![line(&[(6.0, 12.0), (18.0, 12.0)])],
        Glyph::Copy => {
            let mut back = PathData::new();
            back.move_to(15.5, 5.0);
            back.line_to(7.0, 5.0);
            back.quad_to(4.5, 7.5, 4.5, 5.0);
            back.line_to(4.5, 15.5);
            vec![IconOp::Stroke(rrect(9.0, 9.0, 12.0, 12.0, 2.0)), IconOp::Stroke(back)]
        }
        Glyph::ChevronRight => vec![line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)])],
        Glyph::Trash => vec![
            line(&[(3.0, 6.0), (21.0, 6.0)]),
            line(&[(8.0, 6.0), (8.0, 4.0), (16.0, 4.0), (16.0, 6.0)]),
            line(&[(18.5, 6.0), (17.5, 20.5), (6.5, 20.5), (5.5, 6.0)]),
            line(&[(10.0, 11.0), (10.0, 17.0)]),
            line(&[(14.0, 11.0), (14.0, 17.0)]),
        ],
        Glyph::Sparkle => vec![polygon(&[
            (12.0, 2.5),
            (13.7, 10.3),
            (21.5, 12.0),
            (13.7, 13.7),
            (12.0, 21.5),
            (10.3, 13.7),
            (2.5, 12.0),
            (10.3, 10.3),
        ])],
        Glyph::Waves => vec![
            dot(12.0, 12.0, 2.4),
            arc(5.0, -50.0, 50.0),
            arc(5.0, 130.0, 230.0),
            arc(9.5, -50.0, 50.0),
            arc(9.5, 130.0, 230.0),
        ],
        Glyph::Lock => {
            let mut shackle = PathData::new();
            shackle.move_to(8.0, 11.0);
            shackle.line_to(8.0, 8.0);
            shackle.quad_to(16.0, 8.0, 12.0, 2.5);
            shackle.line_to(16.0, 11.0);
            vec![IconOp::Stroke(rrect(5.0, 11.0, 14.0, 10.0, 2.5)), IconOp::Stroke(shackle), dot(12.0, 15.5, 1.5)]
        }
        Glyph::Bolt => {
            vec![polygon(&[(13.0, 2.0), (3.0, 14.0), (12.0, 14.0), (11.0, 22.0), (21.0, 10.0), (12.0, 10.0)])]
        }
        Glyph::File => vec![
            IconOp::Stroke(rrect(5.0, 3.0, 14.0, 18.0, 2.5)),
            line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]),
        ],
        Glyph::ArrowRight => {
            vec![line(&[(4.0, 12.0), (20.0, 12.0)]), line(&[(13.0, 5.0), (20.0, 12.0), (13.0, 19.0)])]
        }
    }
}

/// `EmberIcon(glyph, size:lineWidth:color:)` — defaults: size 16, lineWidth 1.8, color text.
#[derive(Clone, Debug)]
pub struct EmberIcon {
    glyph: Glyph,
    size: f64,
    line_width: f64,
    color: Color,
}

impl EmberIcon {
    pub fn new(glyph: Glyph) -> EmberIcon {
        EmberIcon { glyph, size: 16.0, line_width: 1.8, color: EmberColor::TEXT }
    }

    /// `EmberIcon(glyph, size:, lineWidth:, color:)` in one call.
    pub fn with(glyph: Glyph, size: f64, line_width: f64, color: Color) -> EmberIcon {
        EmberIcon { glyph, size, line_width, color }
    }

    pub fn size(mut self, size: f64) -> Self {
        self.size = size;
        self
    }

    pub fn line_width(mut self, w: f64) -> Self {
        self.line_width = w;
        self
    }

    pub fn color(mut self, c: Color) -> Self {
        self.color = c;
        self
    }
}

impl IntoView for EmberIcon {
    fn into_view(self) -> View {
        let EmberIcon { glyph, size, line_width, color } = self;
        let ops = glyph_ops(glyph);
        Canvas::new(move |ctx: &mut GraphicsContext, canvas: Size| {
            let s = canvas.width / 24.0;
            let stroke = StrokeStyle::round(line_width * s);
            for op in &ops {
                match op {
                    IconOp::Stroke(p) => ctx.stroke(&p.scaled(s), color, stroke.clone()),
                    IconOp::Fill(p) => ctx.fill(&p.scaled(s), color),
                }
            }
        })
        .frame(FrameSpec::fixed(size, size))
    }
}
