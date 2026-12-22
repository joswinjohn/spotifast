//! Turns a plugin's [`Frame`] into egui shapes, for the window, and into
//! pixels, for the pictures a plugin exports.

use egui::epaint::{ClippedShape, Primitive, Vertex};
use egui::{Color32, ColorImage, Mesh, Pos2, Rect, Shape, Stroke, TextureId, Vec2, pos2, vec2};

use super::canvas::{Baseline, Brush, Command, Frame, Mix, Text, area, cross, cut, intersect};
use crate::theme::{self, Icon};

/// How far apart a gradient's colours are worked out, in points.
const GRADIENT_CELL: f32 = 24.0;
/// The widest a gradient is worked out across, in cells.
const GRADIENT_CELLS: f32 = 48.0;

/// A painter that lays text out and paints nothing.
fn scribe(ctx: &egui::Context) -> egui::Painter {
    egui::Painter::new(ctx.clone(), egui::LayerId::background(), Rect::EVERYTHING)
}

fn font(size: f32, weight: u16) -> egui::FontId {
    let size = size.clamp(1.0, 400.0);
    match weight {
        0..=449 => theme::regular(size),
        450..=549 => theme::medium(size),
        550..=649 => theme::semibold(size),
        _ => theme::bold(size),
    }
}

/// How wide and high `text` comes out, and on how many rows.
pub fn measure(ctx: &egui::Context, text: &str, size: f32, weight: u16, wrap: f32) -> [f32; 3] {
    let galley = lay_out(&scribe(ctx), text, size, weight, wrap, Color32::WHITE);
    let size = galley.size();
    [size.x, size.y, galley.rows.len() as f32]
}

fn lay_out(
    painter: &egui::Painter,
    text: &str,
    size: f32,
    weight: u16,
    wrap: f32,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let font = font(size, weight);
    if wrap > 0.0 {
        crate::bidi::layout(painter, text, font, color, wrap, usize::MAX, None)
    } else {
        crate::bidi::layout_line(painter, text, font, color)
    }
}

/// The shapes of `frame`, each with what it is clipped to, moved by `offset`.
pub fn shapes(
    ctx: &egui::Context,
    frame: &Frame,
    offset: Vec2,
    texture: &dyn Fn(u32) -> Option<TextureId>,
) -> Vec<ClippedShape> {
    let painter = scribe(ctx);
    let mut out = Vec::with_capacity(frame.commands.len());
    for command in &frame.commands {
        let (Command::Fill { mix, .. }
        | Command::Stroke { mix, .. }
        | Command::Image { mix, .. }
        | Command::Text { mix, .. }
        | Command::Icon { mix, .. }) = command;
        let clip = frame.clip(mix.clip);
        if !clip.rect.is_positive() || mix.alpha <= 0.0 {
            continue;
        }
        let outline = clip.convex.as_deref().map(Vec::as_slice);
        let mut add = |mut shape: Shape| {
            shape.translate(offset);
            out.push(ClippedShape::new(clip.rect.translate(offset), shape));
        };
        match command {
            Command::Fill { paths, brush, .. } => {
                for path in paths {
                    if let Some(shape) = fill(path, brush, mix, clip.rect, outline) {
                        add(shape);
                    }
                }
            }
            Command::Stroke {
                paths,
                color,
                width,
                ..
            } => {
                let stroke = Stroke::new(*width, mix.color(*color));
                if *width <= 0.0 || (stroke.color.a() == 0 && !mix.lighter) {
                    continue;
                }
                for (path, closed) in paths {
                    add(if *closed {
                        Shape::closed_line(path.clone(), stroke)
                    } else if let [a, b] = path[..] {
                        Shape::line_segment([a, b], stroke)
                    } else {
                        Shape::line(path.clone(), stroke)
                    });
                }
            }
            Command::Image {
                id,
                axes: [x, y],
                origin,
                uv,
                ..
            } => {
                let turn = x.x * y.y - x.y * y.x;
                let Some(texture) = texture(*id).filter(|_| turn.abs() > 1e-6) else {
                    continue;
                };
                let quad = [*origin, *origin + *x, *origin + *x + *y, *origin + *y];
                let shape = match outline {
                    Some(outline) => cut(&quad, outline),
                    None => quad.to_vec(),
                };
                let uv_at = |point: Pos2| {
                    let d = point - *origin;
                    let s = (d.x * y.y - d.y * y.x) / turn;
                    let t = (d.y * x.x - d.x * x.y) / turn;
                    uv.min + vec2(s, t) * uv.size()
                };
                let tint = mix.color([1.0; 4]);
                add(Shape::mesh(soft_picture(
                    &shape,
                    texture,
                    uv_at,
                    tint,
                    outline.is_some(),
                )));
            }
            Command::Text { text, brush, .. } => {
                let color = mix.color(brush.middle());
                if let Some(shape) = self::text(&painter, text, color) {
                    add(shape);
                }
            }
            Command::Icon {
                name,
                at,
                size,
                color,
                ..
            } => {
                if let Some(icon) = icon(name) {
                    let rect = Rect::from_center_size(*at, Vec2::splat(*size));
                    let source = icon.image(Color32::WHITE, *size);
                    let ready = source
                        .load_for_size(ctx, rect.size())
                        .ok()
                        .and_then(|poll| poll.texture_id());
                    if let Some(id) = ready {
                        add(Shape::image(
                            id,
                            rect,
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            mix.color(*color),
                        ));
                    }
                }
            }
        }
    }
    out
}

/// The icons a plugin can name: Spotifast's own, by their file names.
fn icon(name: &str) -> Option<Icon> {
    Some(match name {
        "check" => Icon::Check,
        "copy" => Icon::Copy,
        "expand" => Icon::Expand,
        "eye" => Icon::Eye,
        "eye-off" => Icon::EyeOff,
        "globe" => Icon::Globe,
        "heart" => Icon::Heart,
        "info" => Icon::Info,
        "alert" => Icon::CircleAlert,
        "mic" => Icon::Mic,
        "minus" => Icon::Minus,
        "music" => Icon::Music,
        "next" => Icon::SkipForwardFilled,
        "pause" => Icon::PauseFilled,
        "play" => Icon::PlayFilled,
        "plus" => Icon::Plus,
        "previous" => Icon::SkipBackFilled,
        "refresh" => Icon::Refresh,
        "search" => Icon::Search,
        "settings" => Icon::Settings,
        "share" => Icon::ExternalLink,
        "shrink" => Icon::Shrink,
        "sparkles" => Icon::Sparkles,
        "square" => Icon::Square,
        "x" => Icon::X,
        _ => return None,
    })
}

fn text(painter: &egui::Painter, text: &Text, color: Color32) -> Option<Shape> {
    if text.text.trim().is_empty() || !text.at.is_finite() {
        return None;
    }
    let galley = lay_out(
        painter,
        &text.text,
        text.size,
        text.weight,
        text.wrap,
        color,
    );
    let ascent = galley
        .rows
        .first()
        .and_then(|row| row.row.glyphs.first().map(|glyph| (row.pos.y, glyph)))
        .map_or(text.size, |(top, glyph)| top + glyph.pos.y);
    let bounds = galley.rect;
    let left = if text.wrap > 0.0 && crate::bidi::is_rtl(&text.text) {
        text.wrap - bounds.right()
    } else {
        let room = if text.wrap > 0.0 { text.wrap } else { 0.0 };
        room * text.align - bounds.left() - bounds.width() * text.align
    };
    let up = match text.baseline {
        Baseline::Top => bounds.top(),
        Baseline::Middle => bounds.center().y,
        Baseline::Alphabetic => ascent,
        Baseline::Bottom => bounds.bottom(),
    };
    let galley = crate::ui::lyrics::scaled(galley, text.scale);
    let at = text.at + vec2(left, -up) * text.scale;
    Some(egui::epaint::TextShape::new(at, galley, color).into())
}

fn fill(
    path: &[Pos2],
    brush: &Brush,
    mix: &Mix,
    clip: Rect,
    outline: Option<&[Pos2]>,
) -> Option<Shape> {
    if super::canvas::is_convex(path) {
        let mut shape = match outline {
            Some(outline) => cut(path, outline),
            None => path.to_vec(),
        };
        if shape.len() < 3 {
            return None;
        }
        if area(&shape) < 0.0 {
            shape.reverse();
        }
        return Some(match brush.solid() {
            Some(color) => Shape::convex_polygon(shape, mix.color(color), Stroke::NONE),
            None => Shape::mesh(gradient(&shape, brush, mix, clip)),
        });
    }
    if path.len() < 3 {
        return None;
    }
    // A shape every edge of which can be seen from a point inside, such as a
    // ring of spikes, is a fan from there.
    let heart = match brush {
        Brush::Radial { outer, .. } if sees_all(path, outer.0) => outer.0,
        _ => {
            (path.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2()) / path.len() as f32).to_pos2()
        }
    };
    Some(Shape::mesh(if sees_all(path, heart) {
        fan(path, heart, brush, mix)
    } else {
        ears(path, brush, mix)
    }))
}

fn sees_all(path: &[Pos2], from: Pos2) -> bool {
    let way = area(path).signum();
    (0..path.len()).all(|i| cross(from, path[i], path[(i + 1) % path.len()]) * way >= -1e-3)
}

fn vertex(mesh: &mut Mesh, pos: Pos2, color: Color32) -> u32 {
    mesh.colored_vertex(pos, color);
    mesh.vertices.len() as u32 - 1
}

fn fan(path: &[Pos2], heart: Pos2, brush: &Brush, mix: &Mix) -> Mesh {
    let rings: u32 = if brush.solid().is_some() { 1 } else { 10 };
    let mut mesh = Mesh::default();
    vertex(&mut mesh, heart, mix.color(brush.at(heart)));
    let n = path.len() as u32;
    for ring in 1..=rings {
        for point in path {
            let at = heart + (*point - heart) * (ring as f32 / rings as f32);
            vertex(&mut mesh, at, mix.color(brush.at(at)));
        }
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(0, 1 + i, 1 + j);
        for ring in 1..rings {
            let (inner, outer) = (1 + (ring - 1) * n, 1 + ring * n);
            mesh.add_triangle(inner + i, outer + i, outer + j);
            mesh.add_triangle(inner + i, outer + j, inner + j);
        }
    }
    mesh
}

/// Any simple outline, one ear at a time.
fn ears(path: &[Pos2], brush: &Brush, mix: &Mix) -> Mesh {
    let mut mesh = Mesh::default();
    // The work grows with the square of the points.
    if path.len() > 512 {
        return mesh;
    }
    for point in path {
        vertex(&mut mesh, *point, mix.color(brush.at(*point)));
    }
    let way = area(path).signum();
    let mut left: Vec<usize> = (0..path.len()).collect();
    while left.len() > 2 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let [a, b, c] = [left[(i + n - 1) % n], left[i], left[(i + 1) % n]];
            let [pa, pb, pc] = [path[a], path[b], path[c]];
            cross(pa, pb, pc) * way >= 0.0
                && !left.iter().any(|&other| {
                    let point = path[other];
                    // On an edge counts: the cut would run through a corner.
                    ![pa, pb, pc].contains(&point)
                        && cross(pa, pb, point) * way >= 0.0
                        && cross(pb, pc, point) * way >= 0.0
                        && cross(pc, pa, point) * way >= 0.0
                })
        });
        // An outline that crosses itself runs out of ears.
        let Some(i) = ear else { break };
        mesh.add_triangle(
            left[(i + n - 1) % n] as u32,
            left[i] as u32,
            left[(i + 1) % n] as u32,
        );
        left.remove(i);
    }
    mesh
}

/// A convex shape filled with a gradient, worked out on a grid.
fn gradient(shape: &[Pos2], brush: &Brush, mix: &Mix, clip: Rect) -> Mesh {
    let mut mesh = Mesh::default();
    let bounds = intersect(Rect::from_points(shape), clip);
    if !bounds.is_positive() {
        return mesh;
    }
    let cells = |length: f32| (length / GRADIENT_CELL).ceil().clamp(1.0, GRADIENT_CELLS) as u32;
    let (columns, rows) = (cells(bounds.width()), cells(bounds.height()));
    let at = |column: u32, row: u32| {
        bounds.min + vec2(column as f32 / columns as f32, row as f32 / rows as f32) * bounds.size()
    };
    let inside: Vec<bool> = (0..=rows)
        .flat_map(|row| (0..=columns).map(move |column| (column, row)))
        .map(|(column, row)| {
            let point = at(column, row);
            vertex(&mut mesh, point, mix.color(brush.at(point)));
            (0..shape.len()).all(|i| cross(shape[i], shape[(i + 1) % shape.len()], point) >= -0.01)
        })
        .collect();
    let index = |column: u32, row: u32| row * (columns + 1) + column;
    for row in 0..rows {
        for column in 0..columns {
            let corners = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(x, y)| (column + x, row + y));
            let [a, b, c, d] = corners.map(|(x, y)| index(x, y));
            if [a, b, c, d].iter().all(|&i| inside[i as usize]) {
                mesh.add_triangle(a, b, c);
                mesh.add_triangle(a, c, d);
                continue;
            }
            let part = cut(&corners.map(|(x, y)| at(x, y)), shape);
            if part.len() < 3 {
                continue;
            }
            let first = mesh.vertices.len() as u32;
            for point in &part {
                vertex(&mut mesh, *point, mix.color(brush.at(*point)));
            }
            for i in 1..part.len() as u32 - 1 {
                mesh.add_triangle(first, first + i, first + i + 1);
            }
        }
    }
    mesh
}

/// A convex part of a picture. A `soft` edge fades over the last point, so a
/// round one is not a staircase.
fn soft_picture(
    shape: &[Pos2],
    texture: TextureId,
    uv_at: impl Fn(Pos2) -> Pos2,
    tint: Color32,
    soft: bool,
) -> Mesh {
    let mut mesh = Mesh::with_texture(texture);
    let n = shape.len() as u32;
    if n < 3 {
        return mesh;
    }
    let middle = (shape.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2()) / n as f32).to_pos2();
    let mut put = |pos: Pos2, color: Color32| {
        let uv = uv_at(pos);
        mesh.vertices.push(Vertex { pos, uv, color });
    };
    for point in shape {
        let inward = if soft {
            (middle - *point).normalized() * 0.5
        } else {
            Vec2::ZERO
        };
        put(*point + inward, tint);
    }
    if soft {
        for point in shape {
            put(
                *point - (middle - *point).normalized() * 0.5,
                Color32::TRANSPARENT,
            );
        }
    }
    for i in 1..n - 1 {
        mesh.add_triangle(0, i, i + 1);
    }
    if soft {
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.add_triangle(i, n + i, n + j);
            mesh.add_triangle(i, n + j, j);
        }
    }
    mesh
}

/// Draws tessellated shapes into a picture `width` by `height`, without the
/// graphics card, so an exported picture has a size of its own.
pub fn rasterize(
    primitives: &[egui::ClippedPrimitive],
    [width, height]: [usize; 2],
    texture: &dyn Fn(TextureId) -> Option<std::sync::Arc<ColorImage>>,
) -> ColorImage {
    let mut pixels = vec![[0.0f32; 4]; width * height];
    for primitive in primitives {
        let Primitive::Mesh(mesh) = &primitive.primitive else {
            continue;
        };
        let Some(image) = texture(mesh.texture_id) else {
            continue;
        };
        let clip = primitive.clip_rect;
        let (triangles, _) = mesh.indices.as_chunks::<3>();
        for corners in triangles {
            let [a, b, c] = corners.map(|index| mesh.vertices[index as usize]);
            let whole = cross(a.pos, b.pos, c.pos);
            if whole.abs() < 1e-9 {
                continue;
            }
            // Both ways round fill, and an edge two triangles share belongs
            // to one of them, or see-through shapes would show their seams.
            let (b, c, whole) = if whole < 0.0 {
                (c, b, -whole)
            } else {
                (b, c, whole)
            };
            let bounds = intersect(Rect::from_points(&[a.pos, b.pos, c.pos]), clip);
            if !bounds.is_positive() {
                continue;
            }
            let owns = |from: Pos2, to: Pos2| to.y < from.y || (to.y == from.y && to.x > from.x);
            let covers = |w: f32, from: Pos2, to: Pos2| w > 0.0 || (w == 0.0 && owns(from, to));
            let columns = bounds.left().floor().max(0.0) as usize
                ..(bounds.right().ceil().max(0.0) as usize).min(width);
            for y in bounds.top().floor().max(0.0) as usize
                ..(bounds.bottom().ceil().max(0.0) as usize).min(height)
            {
                for x in columns.clone() {
                    let point = pos2(x as f32 + 0.5, y as f32 + 0.5);
                    let wa = cross(b.pos, c.pos, point);
                    let wb = cross(c.pos, a.pos, point);
                    let wc = cross(a.pos, b.pos, point);
                    if !clip.contains(point)
                        || !covers(wa, b.pos, c.pos)
                        || !covers(wb, c.pos, a.pos)
                        || !covers(wc, a.pos, b.pos)
                    {
                        continue;
                    }
                    let [wa, wb, wc] = [wa, wb, wc].map(|w| w / whole);
                    let uv = a.uv.to_vec2() * wa + b.uv.to_vec2() * wb + c.uv.to_vec2() * wc;
                    let texel = sample(&image, uv);
                    let [ca, cb, cc] = [a.color, b.color, c.color].map(|c| c.to_array());
                    let pixel = &mut pixels[y * width + x];
                    let source: [f32; 4] = std::array::from_fn(|i| {
                        let tint =
                            f32::from(ca[i]) * wa + f32::from(cb[i]) * wb + f32::from(cc[i]) * wc;
                        tint / 255.0 * texel[i]
                    });
                    for i in 0..4 {
                        pixel[i] = source[i] + pixel[i] * (1.0 - source[3]);
                    }
                }
            }
        }
    }
    let pixels = pixels
        .into_iter()
        .map(|[r, g, b, a]| {
            let [r, g, b, a] = [r, g, b, a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            Color32::from_rgba_premultiplied(r, g, b, a)
        })
        .collect();
    ColorImage::new([width, height], pixels)
}

fn sample(image: &ColorImage, uv: Vec2) -> [f32; 4] {
    let [w, h] = image.resolution();
    if w == 0 || h == 0 {
        return [0.0; 4];
    }
    let x = (uv.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (uv.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| image.pixels()[y * w + x].to_array();
    let [a, b, c, d] = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
    std::array::from_fn(|i| {
        let top = f32::from(a[i]) * (1.0 - fx) + f32::from(b[i]) * fx;
        let bottom = f32::from(c[i]) * (1.0 - fx) + f32::from(d[i]) * fx;
        (top * (1.0 - fy) + bottom * fy) / 255.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const PLAIN: Mix = Mix {
        alpha: 1.0,
        lighter: false,
        clip: 0,
    };

    fn covered(mesh: Mesh, size: usize) -> ColorImage {
        let white = Arc::new(ColorImage::filled([1, 1], Color32::WHITE));
        let clip_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(size as f32));
        rasterize(
            &[egui::ClippedPrimitive {
                clip_rect,
                primitive: Primitive::Mesh(mesh),
            }],
            [size, size],
            &|_| Some(white.clone()),
        )
    }

    fn alpha_sum(image: &ColorImage) -> f32 {
        image.pixels().iter().map(|p| f32::from(p.a())).sum::<f32>() / 255.0
    }

    #[test]
    fn a_hollow_outline_leaves_its_hollow_empty() {
        // An L: the corner it lacks stays clear.
        let path = [
            (0., 0.),
            (20., 0.),
            (20., 10.),
            (10., 10.),
            (10., 20.),
            (0., 20.),
        ]
        .map(|(x, y)| pos2(x, y));
        let image = covered(ears(&path, &Brush::Solid([1.0; 4]), &PLAIN), 20);
        assert_eq!(image[(15, 15)].a(), 0);
        assert_eq!(image[(5, 15)].a(), 255);
        assert!((alpha_sum(&image) - 300.0).abs() < 2.0);
    }

    #[test]
    fn see_through_triangles_show_no_seam() {
        let brush = Brush::Linear {
            from: pos2(0.0, 0.0),
            to: pos2(0.0, 1.0),
            stops: vec![(0.0, [1.0, 1.0, 1.0, 0.5])],
        };
        let square = [(0., 0.), (60., 0.), (60., 60.), (0., 60.)].map(|(x, y)| pos2(x, y));
        let clip = Rect::from_min_size(Pos2::ZERO, Vec2::splat(60.0));
        let image = covered(gradient(&square, &brush, &PLAIN, clip), 60);
        assert!(image.pixels().iter().all(|pixel| pixel.a() == 128));
    }

    #[test]
    fn a_ring_of_spikes_is_a_fan() {
        let path: Vec<_> = (0..32)
            .map(|i| {
                let a = i as f32 / 32.0 * std::f32::consts::TAU;
                let r = if i % 2 == 0 { 20.0 } else { 10.0 };
                pos2(25.0 + r * a.cos(), 25.0 + r * a.sin())
            })
            .collect();
        assert!(sees_all(&path, pos2(25.0, 25.0)));
        let image = covered(
            fan(&path, pos2(25.0, 25.0), &Brush::Solid([1.0; 4]), &PLAIN),
            50,
        );
        assert!((alpha_sum(&image) - area(&path).abs() / 2.0).abs() < 25.0);
    }
}
