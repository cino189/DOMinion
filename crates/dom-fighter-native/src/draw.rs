//! 2D drawing helpers on top of `macroquad`: colors, rect construction, rounded and stroked shapes,
//! aligned / wrapped text with font fallback, sub-UV sprites and clipping.
//!
//! All coordinates are logical pixels (`screen_width()` × `screen_height()`), y pointing down.

use anyhow::{Context, Result, anyhow};
use macroquad::miniquad::{self, FilterMode, MipmapFilterMode};
use macroquad::models::{Mesh, draw_mesh};
use macroquad::prelude::{
    Color, Font, Rect, TextParams, Texture2D, Vec2, Vertex, draw_circle, draw_line, draw_rectangle,
    draw_text_ex, load_ttf_font_from_bytes, screen_dpi_scale, vec2,
};
use macroquad::window::get_internal_gl;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

pub const WHITE: Color = rgb(255, 255, 255);

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba(r, g, b, 255)
}

/// Straight (not premultiplied) alpha.
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba(r, g, b, a)
}

/// `c` with its alpha replaced by `a` (0..=255).
pub fn with_alpha(c: Color, a: u8) -> Color {
    Color::new(c.r, c.g, c.b, a as f32 / 255.0)
}

/// `c` with its alpha multiplied by `k` (0..=1).
pub fn fade(c: Color, k: f32) -> Color {
    Color::new(c.r, c.g, c.b, c.a * k.clamp(0.0, 1.0))
}

/// Constructors and accessors `macroquad::Rect` doesn't have.
pub trait RectExt {
    fn from_min_size(min: Vec2, size: Vec2) -> Rect;
    fn from_min_max(min: Vec2, max: Vec2) -> Rect;
    fn from_center_size(center: Vec2, size: Vec2) -> Rect;
    fn min(&self) -> Vec2;
    fn max(&self) -> Vec2;
    fn expand(&self, by: f32) -> Rect;
    fn shrink(&self, by: f32) -> Rect;
}

impl RectExt for Rect {
    fn from_min_size(min: Vec2, size: Vec2) -> Rect {
        Rect::new(min.x, min.y, size.x, size.y)
    }

    fn from_min_max(min: Vec2, max: Vec2) -> Rect {
        Rect::new(min.x, min.y, max.x - min.x, max.y - min.y)
    }

    fn from_center_size(center: Vec2, size: Vec2) -> Rect {
        Self::from_min_size(center - size * 0.5, size)
    }

    fn min(&self) -> Vec2 {
        vec2(self.x, self.y)
    }

    fn max(&self) -> Vec2 {
        vec2(self.x + self.w, self.y + self.h)
    }

    fn expand(&self, by: f32) -> Rect {
        Rect::new(
            self.x - by,
            self.y - by,
            self.w + 2.0 * by,
            self.h + 2.0 * by,
        )
    }

    fn shrink(&self, by: f32) -> Rect {
        self.expand(-by)
    }
}

/// Unit UV rect covering a whole texture.
pub const FULL_UV: Rect = Rect::new(0.0, 0.0, 1.0, 1.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
}

impl Stroke {
    pub const fn new(width: f32, color: Color) -> Self {
        Self { width, color }
    }
}

/// Which side of a rect's edge its border is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Border {
    Inside,
    Outside,
}

/// Which point of the text block is placed at the given position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    LeftTop,
    LeftCenter,
    CenterTop,
    Center,
    CenterBottom,
    RightTop,
    RightCenter,
    RightBottom,
}

impl Align {
    /// Fraction of the block's size to the left of / above the anchor point.
    fn factors(self) -> Vec2 {
        match self {
            Align::LeftTop => vec2(0.0, 0.0),
            Align::LeftCenter => vec2(0.0, 0.5),
            Align::CenterTop => vec2(0.5, 0.0),
            Align::Center => vec2(0.5, 0.5),
            Align::CenterBottom => vec2(0.5, 1.0),
            Align::RightTop => vec2(1.0, 0.0),
            Align::RightCenter => vec2(1.0, 0.5),
            Align::RightBottom => vec2(1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Family {
    Mono,
    Prop,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    size: f32,
    family: Family,
}

/// Monospace text, `size` logical pixels per em.
pub const fn mono(size: f32) -> TextStyle {
    TextStyle {
        size,
        family: Family::Mono,
    }
}

/// Proportional text, `size` logical pixels per em.
pub const fn prop(size: f32) -> TextStyle {
    TextStyle {
        size,
        family: Family::Prop,
    }
}

const HACK: &[u8] = include_bytes!("../../../assets/fonts/Hack-Regular.ttf");
const UBUNTU: &[u8] = include_bytes!("../../../assets/fonts/Ubuntu-Light.ttf");
const NOTO_EMOJI: &[u8] = include_bytes!("../../../assets/fonts/NotoEmoji-Regular.ttf");
const EMOJI_ICONS: &[u8] = include_bytes!("../../../assets/fonts/emoji-icon-font.ttf");

/// Every embedded font, with a visual scale that makes the emoji fonts match the text fonts.
const FONT_FILES: [(&[u8], f32); 4] = [
    (HACK, 1.0),
    (UBUNTU, 1.0),
    (NOTO_EMOJI, 0.81),
    (EMOJI_ICONS, 0.90),
];

/// Indices into `FONT_FILES`, in lookup order. The first one defines the line metrics.
fn fallback_order(family: Family) -> &'static [usize] {
    match family {
        Family::Mono => &[0, 1, 2, 3],
        Family::Prop => &[1, 0, 2, 3],
    }
}

/// The parsed tables of a font: which glyphs it has and its line metrics (in em).
struct FontInfo {
    face: ttf_parser::Face<'static>,
    ascent: f32,
    line_height: f32,
}

impl FontInfo {
    fn parse(bytes: &'static [u8]) -> Result<Self> {
        let face = ttf_parser::Face::parse(bytes, 0).context("parsing embedded font")?;
        let em = face.units_per_em() as f32;
        let ascent = face.ascender() as f32 / em;
        let descent = face.descender() as f32 / em;
        let gap = face.line_gap() as f32 / em;
        Ok(Self {
            face,
            ascent,
            line_height: ascent - descent + gap,
        })
    }
}

fn parse_fonts() -> Result<Vec<FontInfo>> {
    FONT_FILES
        .iter()
        .map(|(bytes, _)| FontInfo::parse(bytes))
        .collect()
}

/// First font of `family` that can draw `c`.
fn find_font(fonts: &[FontInfo], family: Family, c: char) -> Option<usize> {
    fallback_order(family)
        .iter()
        .copied()
        .find(|&i| fonts[i].face.glyph_index(c).is_some())
}

/// The letter inside a circled capital such as `Ⓐ`. None of the fonts has those, so gamepad button
/// names are drawn as a letter in a ring.
fn circled_letter(c: char) -> Option<char> {
    ('Ⓐ'..='Ⓩ')
        .contains(&c)
        .then(|| char::from(b'A' + (c as u32 - 'Ⓐ' as u32) as u8))
}

/// How to rasterize a glyph so it ends up `want` physical pixels per em: the size to pass to
/// macroquad (which multiplies it by the DPI scale and rounds up) and the extra scale to apply.
///
/// Small text is rasterized at its own rounded size, which keeps it crisp. Large text shares coarse
/// size steps so animated headlines don't fill the glyph atlas with a new size every frame.
fn raster_size(want: f32, dpi: f32) -> (u16, f32) {
    let target = if want <= 40.0 {
        want.round().max(1.0)
    } else {
        (want / 16.0).ceil() * 16.0
    };
    let size = (target / dpi).round().max(1.0);
    let actual = (size * dpi).ceil();
    let drawn = if want <= 40.0 { target } else { want };
    (size as u16, drawn / actual)
}

/// Greedy word wrap. `width_of` measures a string in the same unit as `max_width`.
fn wrap_lines(text: &str, max_width: f32, width_of: impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if line.is_empty() {
                line.push_str(word);
                continue;
            }
            let candidate = format!("{line} {word}");
            if width_of(&candidate) <= max_width {
                line = candidate;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            }
        }
        lines.push(line);
    }
    lines
}

/// Points of a rounded rect, clockwise from the top-left corner. The count only depends on
/// `segments`, so outlines with different radii can be stitched into a border.
fn rounded_rect_points(r: Rect, radius: f32, segments: usize) -> Vec<Vec2> {
    let radius = radius.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    let corners = [
        (vec2(r.left() + radius, r.top() + radius), 2.0),
        (vec2(r.right() - radius, r.top() + radius), 3.0),
        (vec2(r.right() - radius, r.bottom() - radius), 0.0),
        (vec2(r.left() + radius, r.bottom() - radius), 1.0),
    ];
    let mut pts = Vec::with_capacity(4 * (segments + 1));
    for (center, quarter) in corners {
        for i in 0..=segments {
            let a = (quarter + i as f32 / segments as f32) * FRAC_PI_2;
            pts.push(center + Vec2::from_angle(a) * radius);
        }
    }
    pts
}

/// Moves every edge of a convex polygon outwards by `by` (inwards if negative).
fn offset_convex(points: &[Vec2], by: f32) -> Vec<Vec2> {
    let n = points.len();
    let area: f32 = (0..n)
        .map(|i| points[i].perp_dot(points[(i + 1) % n]))
        .sum();
    let side = if area >= 0.0 { by } else { -by };
    let normal = |a: Vec2, b: Vec2| {
        let d = (b - a).normalize_or_zero();
        vec2(d.y, -d.x)
    };
    (0..n)
        .map(|i| {
            let p = points[i];
            let n0 = normal(points[(i + n - 1) % n], p);
            let n1 = normal(p, points[(i + 1) % n]);
            // Miter join, limited so that very sharp corners don't shoot off.
            let k = (1.0 + n0.dot(n1)).max(0.25);
            p + (n0 + n1) / k * side
        })
        .collect()
}

fn mesh(points: impl Iterator<Item = Vec2>, indices: Vec<u16>, color: Color) {
    draw_mesh(&Mesh {
        vertices: points
            .map(|p| Vertex::new(p.x, p.y, 0.0, 0.0, 0.0, color))
            .collect(),
        indices,
        texture: None,
    });
}

/// Fills a convex polygon given in either winding order.
pub fn fill_convex(points: &[Vec2], color: Color) {
    if points.len() < 3 {
        return;
    }
    let indices = (1..points.len() as u16 - 1)
        .flat_map(|i| [0, i, i + 1])
        .collect();
    mesh(points.iter().copied(), indices, color);
}

/// Fills the band between two outlines with the same number of points.
fn fill_ring(outer: &[Vec2], inner: &[Vec2], color: Color) {
    let n = outer.len() as u16;
    let indices = (0..n)
        .flat_map(|i| {
            let j = (i + 1) % n;
            [i, j, n + i, n + i, j, n + j]
        })
        .collect();
    mesh(outer.iter().chain(inner).copied(), indices, color);
}

/// Fills a convex polygon and draws an outline centered on its edge.
pub fn convex_with_outline(points: &[Vec2], fill: Color, stroke: Stroke) {
    fill_convex(points, fill);
    let half = stroke.width * 0.5;
    fill_ring(
        &offset_convex(points, half),
        &offset_convex(points, -half),
        stroke.color,
    );
}

fn corner_segments(radius: f32) -> usize {
    ((radius * screen_dpi_scale()).sqrt() * 1.5).ceil().max(2.0) as usize
}

pub fn fill_rect(r: Rect, radius: f32, color: Color) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    if radius <= 0.0 {
        draw_rectangle(r.x, r.y, r.w, r.h, color);
    } else {
        fill_convex(
            &rounded_rect_points(r, radius, corner_segments(radius)),
            color,
        );
    }
}

pub fn stroke_rect(r: Rect, radius: f32, stroke: Stroke, border: Border) {
    let (outer, outer_radius) = match border {
        Border::Inside => (r, radius),
        Border::Outside => (
            r.expand(stroke.width),
            if radius > 0.0 {
                radius + stroke.width
            } else {
                0.0
            },
        ),
    };
    let width = stroke.width.min(outer.w * 0.5).min(outer.h * 0.5);
    if width <= 0.0 {
        return;
    }
    let segments = corner_segments(outer_radius);
    fill_ring(
        &rounded_rect_points(outer, outer_radius, segments),
        &rounded_rect_points(outer.shrink(width), outer_radius - width, segments),
        stroke.color,
    );
}

pub fn fill_and_stroke_rect(r: Rect, radius: f32, fill: Color, stroke: Stroke, border: Border) {
    fill_rect(r, radius, fill);
    stroke_rect(r, radius, stroke, border);
}

pub fn line(a: Vec2, b: Vec2, stroke: Stroke) {
    draw_line(a.x, a.y, b.x, b.y, stroke.width, stroke.color);
}

fn circle_points(center: Vec2, r: f32) -> Vec<Vec2> {
    let n = ((r * screen_dpi_scale()).sqrt() * 6.0).clamp(12.0, 128.0) as usize;
    (0..n)
        .map(|i| center + Vec2::from_angle(i as f32 / n as f32 * 4.0 * FRAC_PI_2) * r)
        .collect()
}

pub fn fill_circle(center: Vec2, r: f32, color: Color) {
    if r <= 4.0 {
        draw_circle(center.x, center.y, r, color);
    } else {
        fill_convex(&circle_points(center, r), color);
    }
}

/// Circle outline centered on radius `r`.
pub fn stroke_circle(center: Vec2, r: f32, stroke: Stroke) {
    let points = circle_points(center, r);
    let half = stroke.width * 0.5;
    fill_ring(
        &offset_convex(&points, half),
        &offset_convex(&points, -half),
        stroke.color,
    );
}

/// Corners of a `size` box rotated by `angle` around its center, clockwise from the top-left.
pub fn rotated_quad(center: Vec2, size: Vec2, angle: f32) -> [Vec2; 4] {
    let (h, rot) = (size * 0.5, Vec2::from_angle(angle));
    [
        vec2(-h.x, -h.y),
        vec2(h.x, -h.y),
        vec2(h.x, h.y),
        vec2(-h.x, h.y),
    ]
    .map(|p| center + rot.rotate(p))
}

/// Draws the `uv` part of `texture` (0..=1 texture coordinates) onto a quad given clockwise from its
/// top-left corner. A negative `uv.w` mirrors it.
pub fn textured_quad(texture: &Texture2D, corners: [Vec2; 4], uv: Rect, tint: Color) {
    let uvs = [
        (uv.left(), uv.top()),
        (uv.right(), uv.top()),
        (uv.right(), uv.bottom()),
        (uv.left(), uv.bottom()),
    ];
    draw_mesh(&Mesh {
        vertices: corners
            .iter()
            .zip(uvs)
            .map(|(p, (u, v))| Vertex::new(p.x, p.y, 0.0, u, v, tint))
            .collect(),
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: Some(texture.weak_clone()),
    });
}

/// Draws the `uv` part of `texture` stretched over `dest`.
pub fn textured_rect(texture: &Texture2D, dest: Rect, uv: Rect, tint: Color) {
    let corners = [
        dest.min(),
        vec2(dest.right(), dest.top()),
        dest.max(),
        vec2(dest.left(), dest.bottom()),
    ];
    textured_quad(texture, corners, uv, tint);
}

/// Logical rect to the physical-pixel `(x, y, w, h)` the scissor test uses.
fn scissor_px(r: Rect, dpi: f32) -> (i32, i32, i32, i32) {
    let (x0, y0) = ((r.left() * dpi).round(), (r.top() * dpi).round());
    let (x1, y1) = ((r.right() * dpi).round(), (r.bottom() * dpi).round());
    (
        x0 as i32,
        y0 as i32,
        (x1 - x0).max(0.0) as i32,
        (y1 - y0).max(0.0) as i32,
    )
}

/// Runs `f` with drawing restricted to `r`. Does not nest: the clip is cleared afterwards.
pub fn with_clip(r: Rect, f: impl FnOnce()) {
    let set = |clip| {
        // SAFETY: called from the render loop, where macroquad's context exists; the returned
        // borrow ends within this statement.
        unsafe { get_internal_gl() }.quad_gl.scissor(clip);
    };
    set(Some(scissor_px(r, screen_dpi_scale())));
    f();
    set(None);
}

/// Largest texture side the GPU accepts, also bounded by macroquad's `u16` image sizes.
pub fn max_texture_side() -> u32 {
    let mut side: i32 = 0;
    // SAFETY: only called once the window (and so the GL context) exists; writes one integer.
    unsafe {
        miniquad::gl::glGetIntegerv(miniquad::gl::GL_MAX_TEXTURE_SIZE, &mut side);
    }
    (side.max(2048) as u32).min(u16::MAX as u32)
}

/// Uploads an image with linear filtering. `mipmaps` keeps art that is drawn much smaller than its
/// source from shimmering.
pub fn upload_texture(img: &image::RgbaImage, mipmaps: bool) -> Result<Texture2D> {
    let side = |v: u32| u16::try_from(v).map_err(|_| anyhow!("image side {v} is too large"));
    let tex = Texture2D::from_rgba8(side(img.width())?, side(img.height())?, img.as_raw());
    tex.set_filter(FilterMode::Linear);
    if mipmaps {
        let id = tex.raw_miniquad_id();
        // SAFETY: as in `with_clip`.
        let ctx = unsafe { get_internal_gl() }.quad_context;
        ctx.texture_generate_mipmaps(id);
        ctx.texture_set_min_filter(id, FilterMode::Linear, MipmapFilterMode::Linear);
    }
    Ok(tex)
}

/// The embedded fonts, uploaded and ready to draw.
pub struct Fonts {
    fonts: Vec<Font>,
    info: Vec<FontInfo>,
    /// Which font draws a character, so the font tables are only searched once.
    lookup: RefCell<HashMap<(Family, char), Option<usize>>>,
}

impl Fonts {
    pub fn load() -> Result<Self> {
        let fonts = FONT_FILES
            .iter()
            .map(|(bytes, _)| {
                load_ttf_font_from_bytes(bytes).map_err(|e| anyhow!("loading embedded font: {e}"))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            fonts,
            info: parse_fonts()?,
            lookup: RefCell::default(),
        })
    }

    fn font_for(&self, family: Family, c: char) -> Option<usize> {
        *self
            .lookup
            .borrow_mut()
            .entry((family, c))
            .or_insert_with(|| find_font(&self.info, family, c))
    }

    /// Horizontal advance of `c` in logical pixels.
    fn advance(&self, c: char, style: TextStyle) -> f32 {
        if circled_letter(c).is_some() {
            return style.size * 1.1;
        }
        let Some(i) = self.font_for(style.family, c) else {
            return style.size * 0.5;
        };
        let face = &self.info[i].face;
        let units = face
            .glyph_index(c)
            .and_then(|g| face.glyph_hor_advance(g))
            .unwrap_or(0);
        units as f32 / face.units_per_em() as f32 * FONT_FILES[i].1 * style.size
    }

    fn width(&self, text: &str, style: TextStyle) -> f32 {
        text.chars().map(|c| self.advance(c, style)).sum()
    }

    fn metrics(&self, style: TextStyle) -> &FontInfo {
        &self.info[fallback_order(style.family)[0]]
    }

    /// Draws one glyph with its origin at `pen` on the baseline.
    fn glyph(&self, c: char, pen: Vec2, style: TextStyle, color: Color) {
        let dpi = screen_dpi_scale();
        if let Some(letter) = circled_letter(c) {
            let center = pen + vec2(0.55, -0.36) * style.size;
            let ring = Stroke::new((style.size * 0.07).max(1.0 / dpi), color);
            stroke_circle(center, style.size * 0.47, ring);
            let small = TextStyle {
                size: style.size * 0.68,
                ..style
            };
            let offset = vec2(-self.advance(letter, small) * 0.5, small.size * 0.36);
            self.glyph(letter, center + offset, small, color);
            return;
        }
        let Some(i) = self.font_for(style.family, c) else {
            return;
        };
        let (font_size, font_scale) = raster_size(style.size * FONT_FILES[i].1 * dpi, dpi);
        // Glyph bitmaps start on whole physical pixels, otherwise they get blurred.
        let pen = (pen * dpi).round() / dpi;
        draw_text_ex(
            c.encode_utf8(&mut [0; 4]),
            pen.x,
            pen.y,
            TextParams {
                font: Some(&self.fonts[i]),
                font_size,
                font_scale,
                color,
                ..Default::default()
            },
        );
    }

    fn draw_line(&self, text: &str, left_top: Vec2, style: TextStyle, color: Color) {
        let mut pen = left_top + vec2(0.0, self.metrics(style).ascent * style.size);
        for c in text.chars() {
            if !c.is_whitespace() {
                self.glyph(c, pen, style, color);
            }
            pen.x += self.advance(c, style);
        }
    }

    /// Draws `text` (lines separated by `\n`) with the `align` point of its block at `pos`.
    pub fn draw(
        &self,
        text: impl AsRef<str>,
        pos: Vec2,
        align: Align,
        style: TextStyle,
        color: Color,
    ) {
        let text = text.as_ref();
        let line_h = self.metrics(style).line_height * style.size;
        let factors = align.factors();
        let mut y = pos.y - line_h * text.split('\n').count() as f32 * factors.y;
        for line in text.split('\n') {
            let x = pos.x - self.width(line, style) * factors.x;
            self.draw_line(line, vec2(x, y), style, color);
            y += line_h;
        }
    }

    /// Draws `text` word-wrapped to the width of `r`, clipped to `r`.
    pub fn draw_wrapped(&self, text: &str, r: Rect, style: TextStyle, color: Color) {
        let line_h = self.metrics(style).line_height * style.size;
        with_clip(r, || {
            let mut y = r.top();
            for line in wrap_lines(text, r.w, |s| self.width(s, style)) {
                self.draw_line(&line, vec2(r.left(), y), style, color);
                y += line_h;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ui_symbol_can_be_drawn() {
        let fonts = parse_fonts().expect("embedded fonts parse");
        for c in "AZaz09★ⒶⒷ▶▲▼←→↑↓·…—|&'".chars() {
            for family in [Family::Mono, Family::Prop] {
                assert!(
                    circled_letter(c).is_some() || find_font(&fonts, family, c).is_some(),
                    "no {family:?} glyph for {c}"
                );
            }
        }
        assert_eq!(circled_letter('Ⓑ'), Some('B'));
        assert_eq!(circled_letter('B'), None);
    }

    #[test]
    fn wrapping_keeps_every_word_and_respects_the_width() {
        let width = |s: &str| s.chars().count() as f32;
        let lines = wrap_lines("one two three\nfour extraordinarily", 8.0, width);
        assert_eq!(lines, ["one two", "three", "four", "extraordinarily"]);
    }

    #[test]
    fn small_text_is_rasterized_unscaled_at_whole_dpi_scales() {
        assert_eq!(raster_size(12.3, 1.0), (12, 1.0));
        assert_eq!(raster_size(24.0, 2.0), (12, 1.0));
        // Large sizes are drawn at exactly the requested size from a shared, larger bitmap.
        let (size, scale) = raster_size(100.0, 1.0);
        assert_eq!(size, 112);
        assert!((size as f32 * scale - 100.0).abs() < 0.01);
    }

    #[test]
    fn scissor_uses_physical_pixels() {
        let r = Rect::new(10.0, 20.0, 30.5, 40.0);
        assert_eq!(scissor_px(r, 1.0), (10, 20, 31, 40));
        assert_eq!(scissor_px(r, 2.0), (20, 40, 61, 80));
    }

    #[test]
    fn offsetting_a_square_moves_its_edges_in_both_windings() {
        let square = [
            vec2(0.0, 0.0),
            vec2(10.0, 0.0),
            vec2(10.0, 10.0),
            vec2(0.0, 10.0),
        ];
        let mut reversed = square;
        reversed.reverse();
        for pts in [square, reversed] {
            for (p, q) in pts.iter().zip(offset_convex(&pts, 1.0)) {
                let outwards = (*p - vec2(5.0, 5.0)).signum();
                assert!((q - (*p + outwards)).length() < 1e-4, "{p} -> {q}");
            }
        }
    }

    #[test]
    fn rounded_rect_stays_inside_its_bounds() {
        let r = Rect::new(5.0, 5.0, 20.0, 8.0);
        for p in rounded_rect_points(r, 50.0, 4) {
            assert!(p.x >= 4.999 && p.x <= 25.001 && p.y >= 4.999 && p.y <= 13.001);
        }
    }
}
