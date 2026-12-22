//! What a plugin drew in one frame: a list of commands in the view's own
//! coordinates, recorded on the plugin's thread and painted on the UI's.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Vec2, pos2};

/// More than any sensible frame needs; a plugin past it draws no more.
const MAX_COMMANDS: usize = 20_000;
const MAX_POINTS: usize = 400_000;
const MAX_TEXT: usize = 20_000;

#[derive(Clone, Debug)]
pub struct Picture {
    pub id: u32,
    pub pixels: Arc<egui::ColorImage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    /// A convex outline inside `rect`, when the clip is not the rectangle.
    pub convex: Option<Arc<Vec<Pos2>>>,
}

/// A colour with straight alpha, each channel from 0 to 1.
pub type Rgba = [f32; 4];

#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    Solid(Rgba),
    Linear {
        from: Pos2,
        to: Pos2,
        stops: Vec<(f32, Rgba)>,
    },
    Radial {
        inner: (Pos2, f32),
        outer: (Pos2, f32),
        stops: Vec<(f32, Rgba)>,
    },
}

/// How a command mixes with what is under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub alpha: f32,
    /// Adds light instead of covering.
    pub lighter: bool,
    pub clip: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Baseline {
    Top,
    Middle,
    Alphabetic,
    Bottom,
}

#[derive(Clone, Debug)]
pub struct Text {
    pub text: String,
    pub at: Pos2,
    pub size: f32,
    pub weight: u16,
    /// 0 left, 0.5 centre, 1 right.
    pub align: f32,
    pub baseline: Baseline,
    /// The width to wrap to, or 0 for one line.
    pub wrap: f32,
    pub scale: f32,
}

#[derive(Clone, Debug)]
pub enum Command {
    Fill {
        paths: Vec<Vec<Pos2>>,
        brush: Brush,
        mix: Mix,
    },
    Stroke {
        paths: Vec<(Vec<Pos2>, bool)>,
        color: Rgba,
        width: f32,
        mix: Mix,
    },
    Image {
        id: u32,
        /// Where the unit square lands: x and y axes, and the origin.
        axes: [Vec2; 2],
        origin: Pos2,
        uv: Rect,
        mix: Mix,
    },
    Text {
        text: Text,
        brush: Brush,
        mix: Mix,
    },
    Icon {
        name: String,
        at: Pos2,
        size: f32,
        color: Rgba,
        mix: Mix,
    },
}

/// Somewhere to click.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: String,
    pub label: String,
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub size: Vec2,
    pub commands: Vec<Command>,
    pub clips: Vec<Clip>,
    pub hits: Vec<Hit>,
    pub pictures: HashMap<u32, Picture>,
    /// The plugin wants the next frame as soon as there is one.
    pub animate: bool,
    points: usize,
}

impl Frame {
    pub fn new(size: Vec2) -> Self {
        Self {
            size,
            commands: Vec::new(),
            clips: vec![Clip {
                rect: Rect::from_min_size(Pos2::ZERO, size),
                convex: None,
            }],
            hits: Vec::new(),
            pictures: HashMap::new(),
            animate: false,
            points: 0,
        }
    }

    pub fn clip(&self, index: usize) -> &Clip {
        self.clips.get(index).unwrap_or(&self.clips[0])
    }

    pub fn push(&mut self, command: Command) {
        let points = match &command {
            Command::Fill { paths, .. } => paths.iter().map(Vec::len).sum(),
            Command::Stroke { paths, .. } => paths.iter().map(|(path, _)| path.len()).sum(),
            Command::Text { text, .. } if text.text.len() > MAX_TEXT => return,
            _ => 1,
        };
        if self.commands.len() < MAX_COMMANDS && self.points + points < MAX_POINTS {
            self.points += points;
            self.commands.push(command);
        }
    }

    /// Narrows clip `parent` to `outline` and returns the new clip's index.
    /// An outline that is not convex clips to the box around it.
    pub fn add_clip(&mut self, outline: Vec<Pos2>, parent: usize) -> usize {
        if self.clips.len() >= MAX_COMMANDS {
            return parent;
        }
        let parent = self.clip(parent).clone();
        let bounds = if outline.is_empty() {
            Rect::from_min_size(Pos2::ZERO, Vec2::ZERO)
        } else {
            Rect::from_points(&outline)
        };
        let rect = intersect(parent.rect, bounds);
        let convex = if is_box(&outline) || !is_convex(&outline) {
            parent.convex
        } else {
            let outline = match &parent.convex {
                Some(held) => cut(&outline, held),
                None => outline,
            };
            Some(Arc::new(outline))
        };
        self.clips.push(Clip { rect, convex });
        self.clips.len() - 1
    }
}

/// The overlap, or an empty rectangle rather than an inside-out one.
pub fn intersect(a: Rect, b: Rect) -> Rect {
    let both = a.intersect(b);
    if both.is_positive() {
        both
    } else {
        Rect::from_min_size(a.min, Vec2::ZERO)
    }
}

/// Splits canvas points, flat x and y pairs, at `starts`, which holds for
/// each subpath its first point and whether it is closed. Points that are
/// not numbers are dropped.
pub fn subpaths(points: &[f64], starts: &[f64]) -> Vec<(Vec<Pos2>, bool)> {
    let (starts, _) = starts.as_chunks::<2>();
    let (points, _) = points.as_chunks::<2>();
    let mut paths = Vec::with_capacity(starts.len());
    for (index, [start, closed]) in starts.iter().enumerate() {
        let start = (*start as usize).min(points.len());
        let end = starts
            .get(index + 1)
            .map_or(points.len(), |next| next[0] as usize)
            .clamp(start, points.len());
        let mut path: Vec<_> = points[start..end]
            .iter()
            .map(|[x, y]| pos2(*x as f32, *y as f32))
            .filter(|point| point.is_finite())
            .collect();
        // Where one curve meets the next, a point often comes twice, which
        // has no direction to shade an edge by.
        path.dedup_by(|a, b| (*a - *b).length_sq() < 1e-4);
        if *closed != 0.0 && path.len() > 2 && (path[0] - path[path.len() - 1]).length_sq() < 1e-4 {
            path.pop();
        }
        if path.len() > 1 {
            paths.push((path, *closed != 0.0));
        }
    }
    paths
}

fn is_box(points: &[Pos2]) -> bool {
    points.len() == 4 && {
        let bounds = Rect::from_points(points);
        points.iter().all(|point| {
            ((point.x - bounds.left()).abs() < 0.01 || (point.x - bounds.right()).abs() < 0.01)
                && ((point.y - bounds.top()).abs() < 0.01
                    || (point.y - bounds.bottom()).abs() < 0.01)
        })
    }
}

pub fn cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// Twice the area, positive when the points run clockwise on screen.
pub fn area(points: &[Pos2]) -> f32 {
    (0..points.len())
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum()
}

pub fn is_convex(points: &[Pos2]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let slack = area(points).abs() * 1e-5 + 1e-3;
    let (mut left, mut right) = (false, false);
    let mut turned = 0.0;
    for i in 0..points.len() {
        let [a, b, c] = [0, 1, 2].map(|k| points[(i + k) % points.len()]);
        let turn = cross(a, b, c);
        left |= turn < -slack;
        right |= turn > slack;
        let (ab, bc) = (b - a, c - b);
        if ab.length_sq() > 1e-8 && bc.length_sq() > 1e-8 {
            turned += turn.atan2(ab.dot(bc));
        }
    }
    // One full turn: a star that crosses itself only ever turns one way too.
    !(left && right) && turned.abs() < 1.5 * std::f32::consts::TAU
}

/// The part of `shape` inside the convex `outline`.
pub fn cut(shape: &[Pos2], outline: &[Pos2]) -> Vec<Pos2> {
    let way = area(outline).signum();
    let mut kept = shape.to_vec();
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        if kept.is_empty() {
            break;
        }
        let side = |point: Pos2| cross(a, b, point) * way;
        let mut next = Vec::with_capacity(kept.len() + 1);
        for j in 0..kept.len() {
            let (from, to) = (kept[j], kept[(j + 1) % kept.len()]);
            let (d0, d1) = (side(from), side(to));
            if d0 >= 0.0 {
                next.push(from);
            }
            if (d0 >= 0.0) != (d1 >= 0.0) {
                next.push(from + (to - from) * (d0 / (d0 - d1)));
            }
        }
        kept = next;
    }
    kept
}

impl Brush {
    pub fn at(&self, point: Pos2) -> Rgba {
        match self {
            Brush::Solid(color) => *color,
            Brush::Linear { from, to, stops } => {
                let along = *to - *from;
                let length = along.length_sq();
                let t = if length > 0.0 {
                    (point - *from).dot(along) / length
                } else {
                    1.0
                };
                along_stops(stops, t)
            }
            Brush::Radial {
                inner: (c0, r0),
                outer: (c1, r1),
                stops,
            } => {
                // The largest circle between the two that passes `point`.
                let (dc, dr, dp) = (*c1 - *c0, r1 - r0, point - *c0);
                let a = dc.length_sq() - dr * dr;
                let b = dp.dot(dc) + r0 * dr;
                let c = dp.length_sq() - r0 * r0;
                let t = if a.abs() < 1e-6 {
                    if b.abs() < 1e-6 { 1.0 } else { c / (2.0 * b) }
                } else {
                    let root = (b * b - a * c).max(0.0).sqrt();
                    ((b + root) / a).max((b - root) / a)
                };
                along_stops(stops, t)
            }
        }
    }

    pub fn solid(&self) -> Option<Rgba> {
        match self {
            Brush::Solid(color) => Some(*color),
            _ => None,
        }
    }

    /// One colour standing for the whole brush, for thin things like lines.
    pub fn middle(&self) -> Rgba {
        match self {
            Brush::Solid(color) => *color,
            Brush::Linear { stops, .. } | Brush::Radial { stops, .. } => along_stops(stops, 0.5),
        }
    }
}

fn along_stops(stops: &[(f32, Rgba)], t: f32) -> Rgba {
    let Some(first) = stops.first() else {
        return [0.0; 4];
    };
    let next = stops.partition_point(|(offset, _)| *offset <= t);
    if next == 0 {
        return first.1;
    }
    let (from, a) = stops[next - 1];
    let Some((to, b)) = stops.get(next) else {
        return a;
    };
    let k = ((t - from) / (to - from).max(1e-6)).clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}

impl Mix {
    /// `color` as egui paints it. A colour that adds light is one with its
    /// light kept and its cover taken away.
    pub fn color(&self, [r, g, b, a]: Rgba) -> Color32 {
        let a = (a * self.alpha).clamp(0.0, 1.0);
        let byte = |value: f32| (value.clamp(0.0, 1.0) * a * 255.0).round() as u8;
        let cover = if self.lighter {
            0
        } else {
            (a * 255.0).round() as u8
        };
        Color32::from_rgba_premultiplied(byte(r), byte(g), byte(b), cover)
    }
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()` and a few names. What
/// cannot be read is transparent.
pub fn color(text: &str) -> Rgba {
    let text = text.trim();
    let read = || -> Option<Rgba> {
        if let Some(hex) = text.strip_prefix('#') {
            let digit = |at: usize, len: usize| {
                let part = hex.get(at * len..(at + 1) * len)?;
                let value = u8::from_str_radix(part, 16).ok()?;
                Some(f32::from(if len == 1 { value * 17 } else { value }) / 255.0)
            };
            let len = if hex.len() < 6 { 1 } else { 2 };
            let alpha = if hex.len() == 4 * len {
                digit(3, len)?
            } else {
                1.0
            };
            return Some([digit(0, len)?, digit(1, len)?, digit(2, len)?, alpha]);
        }
        if let Some((_, rest)) = text.split_once('(') {
            let parts: Vec<f32> = rest
                .trim_end_matches(')')
                .split([',', ' ', '/'])
                .filter(|part| !part.is_empty())
                .map(|part| match part.strip_suffix('%') {
                    Some(percent) => percent.parse::<f32>().map(|value| value / 100.0),
                    None => part.parse(),
                })
                .collect::<Result<_, _>>()
                .ok()?;
            let [r, g, b] = *parts.first_chunk::<3>()?;
            let alpha = parts.get(3).copied().unwrap_or(1.0);
            return Some([r / 255.0, g / 255.0, b / 255.0, alpha]);
        }
        match text {
            "white" => Some([1.0; 4]),
            "black" => Some([0.0, 0.0, 0.0, 1.0]),
            _ => None,
        }
    };
    read()
        .filter(|color| color.iter().all(|value| value.is_finite()))
        .unwrap_or([0.0; 4])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(n: usize) -> Vec<Pos2> {
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                pos2(50.0 + 40.0 * a.cos(), 50.0 + 40.0 * a.sin())
            })
            .collect()
    }

    #[test]
    fn colours_read_as_css_writes_them() {
        assert_eq!(color("#fff"), [1.0; 4]);
        assert_eq!(color("#ff000080")[3], 128.0 / 255.0);
        assert_eq!(color("rgba(255,0,0,0.5)"), [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(color("rgb(0 0 255 / 50%)"), [0.0, 0.0, 1.0, 0.5]);
        for bad in ["", "#", "#é1", "rgb(", "rgba(NaN,0,0,1)", "nonsense"] {
            assert_eq!(color(bad), [0.0; 4], "{bad}");
        }
    }

    #[test]
    fn a_circle_is_convex_and_a_star_is_not() {
        assert!(is_convex(&circle(48)));
        let five = circle(5);
        let star: Vec<_> = (0..5).map(|i| five[i * 2 % 5]).collect();
        assert!(!is_convex(&star));
    }

    #[test]
    fn clips_narrow_and_never_turn_inside_out() {
        let mut frame = Frame::new(Vec2::splat(100.0));
        let round = frame.add_clip(circle(32), 0);
        assert!(frame.clip(round).convex.is_some());
        let far = [
            pos2(200.0, 200.0),
            pos2(300.0, 200.0),
            pos2(300.0, 300.0),
            pos2(200.0, 300.0),
        ];
        let gone = frame.add_clip(far.to_vec(), round);
        assert!(!frame.clip(gone).rect.is_positive());
        assert!(frame.clip(gone).rect.width() >= 0.0);
        assert_eq!(frame.clip(9999), frame.clip(0));
    }

    #[test]
    fn a_gradient_follows_its_circles() {
        let brush = Brush::Radial {
            inner: (pos2(0.0, 0.0), 0.0),
            outer: (pos2(0.0, 0.0), 10.0),
            stops: vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0; 4])],
        };
        assert!((brush.at(pos2(5.0, 0.0))[0] - 0.5).abs() < 1e-4);
        assert_eq!(brush.at(pos2(50.0, 0.0)), [1.0; 4]);
    }

    #[test]
    fn light_is_added_without_covering() {
        let mix = Mix {
            alpha: 0.5,
            lighter: true,
            clip: 0,
        };
        let added = mix.color([1.0, 0.0, 0.0, 1.0]);
        assert_eq!((added.r(), added.a()), (128, 0));
    }

    #[test]
    fn broken_points_and_starts_are_survived() {
        assert!(subpaths(&[f64::NAN, 0.0, 1.0, 1.0], &[0.0, 0.0]).is_empty());
        assert!(subpaths(&[0.0, 0.0], &[900.0, 0.0, -5.0, 1.0]).is_empty());
        let twice = [0.0, 0.0, 5.0, 0.0, 5.0, 0.0, 5.0, 5.0, 0.0, 0.0];
        assert_eq!(subpaths(&twice, &[0.0, 1.0])[0].0.len(), 3);
        let mut frame = Frame::new(Vec2::splat(10.0));
        for _ in 0..MAX_COMMANDS + 5 {
            frame.push(Command::Fill {
                paths: vec![],
                brush: Brush::Solid([1.0; 4]),
                mix: Mix {
                    alpha: 1.0,
                    lighter: false,
                    clip: 0,
                },
            });
        }
        assert_eq!(frame.commands.len(), MAX_COMMANDS);
    }
}
