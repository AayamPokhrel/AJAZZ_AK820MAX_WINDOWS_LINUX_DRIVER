use std::ops::{Add, AddAssign, Mul, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

#[inline]
pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub fn splat(v: f32) -> Self {
        Self { x: v, y: v }
    }

    #[inline]
    pub fn angled(angle: f32) -> Self {
        Self {
            x: angle.cos(),
            y: angle.sin(),
        }
    }

    #[inline]
    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    #[inline]
    pub fn length_sq(self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    #[inline]
    pub fn normalized(self) -> Self {
        let l = self.length();
        if l > 1e-6 {
            Self {
                x: self.x / l,
                y: self.y / l,
            }
        } else {
            Self::ZERO
        }
    }

    #[inline]
    pub fn rot90(self) -> Self {
        Self {
            x: -self.y,
            y: self.x,
        }
    }

    #[inline]
    pub fn min_elem(self) -> f32 {
        self.x.min(self.y)
    }
}

impl Add for Vec2 {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self {
            x: self.x + o.x,
            y: self.y + o.y,
        }
    }
}

impl Sub for Vec2 {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self {
            x: self.x - o.x,
            y: self.y - o.y,
        }
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
        }
    }
}

impl Mul<Vec2> for f32 {
    type Output = Vec2;
    #[inline]
    fn mul(self, v: Vec2) -> Vec2 {
        Vec2 {
            x: self * v.x,
            y: self * v.y,
        }
    }
}

impl Mul<Vec2> for Vec2 {
    type Output = Vec2;
    #[inline]
    fn mul(self, o: Vec2) -> Vec2 {
        Vec2 {
            x: self.x * o.x,
            y: self.y * o.y,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pos2 {
    pub x: f32,
    pub y: f32,
}

#[inline]
pub const fn pos2(x: f32, y: f32) -> Pos2 {
    Pos2 { x, y }
}

impl Pos2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub fn distance(self, o: Self) -> f32 {
        (self - o).length()
    }
}

impl Add<Vec2> for Pos2 {
    type Output = Self;
    #[inline]
    fn add(self, v: Vec2) -> Self {
        Self {
            x: self.x + v.x,
            y: self.y + v.y,
        }
    }
}

impl AddAssign<Vec2> for Pos2 {
    #[inline]
    fn add_assign(&mut self, v: Vec2) {
        self.x += v.x;
        self.y += v.y;
    }
}

impl Sub<Vec2> for Pos2 {
    type Output = Self;
    #[inline]
    fn sub(self, v: Vec2) -> Self {
        Self {
            x: self.x - v.x,
            y: self.y - v.y,
        }
    }
}

impl SubAssign<Vec2> for Pos2 {
    #[inline]
    fn sub_assign(&mut self, v: Vec2) {
        self.x -= v.x;
        self.y -= v.y;
    }
}

impl Sub for Pos2 {
    type Output = Vec2;
    #[inline]
    fn sub(self, o: Self) -> Vec2 {
        Vec2 {
            x: self.x - o.x,
            y: self.y - o.y,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub min: Pos2,
    pub max: Pos2,
}

impl Rect {
    pub const NOTHING: Self = Self {
        min: pos2(f32::INFINITY, f32::INFINITY),
        max: pos2(f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    #[inline]
    pub fn from_min_max(min: Pos2, max: Pos2) -> Self {
        Self { min, max }
    }

    #[inline]
    pub fn from_min_size(min: Pos2, size: Vec2) -> Self {
        Self {
            min,
            max: min + size,
        }
    }

    #[inline]
    pub fn from_center_size(center: Pos2, size: Vec2) -> Self {
        let half = size * 0.5;
        Self {
            min: center - half,
            max: center + half,
        }
    }

    #[inline]
    pub fn from_two_pos(a: Pos2, b: Pos2) -> Self {
        Self {
            min: pos2(a.x.min(b.x), a.y.min(b.y)),
            max: pos2(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    #[inline]
    pub fn width(self) -> f32 {
        (self.max.x - self.min.x).max(0.0)
    }

    #[inline]
    pub fn height(self) -> f32 {
        (self.max.y - self.min.y).max(0.0)
    }

    #[inline]
    pub fn size(self) -> Vec2 {
        vec2(self.width(), self.height())
    }

    #[inline]
    pub fn left(self) -> f32 {
        self.min.x
    }

    #[inline]
    pub fn right(self) -> f32 {
        self.max.x
    }

    #[inline]
    pub fn top(self) -> f32 {
        self.min.y
    }

    #[inline]
    pub fn bottom(self) -> f32 {
        self.max.y
    }

    #[inline]
    pub fn center(self) -> Pos2 {
        pos2(
            (self.min.x + self.max.x) * 0.5,
            (self.min.y + self.max.y) * 0.5,
        )
    }

    #[inline]
    pub fn left_center(self) -> Pos2 {
        pos2(self.min.x, (self.min.y + self.max.y) * 0.5)
    }

    #[inline]
    pub fn right_center(self) -> Pos2 {
        pos2(self.max.x, (self.min.y + self.max.y) * 0.5)
    }

    #[inline]
    pub fn right_top(self) -> Pos2 {
        pos2(self.max.x, self.min.y)
    }

    #[inline]
    pub fn is_positive(self) -> bool {
        self.max.x > self.min.x && self.max.y > self.min.y
    }

    #[inline]
    pub fn contains(self, p: Pos2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    #[inline]
    pub fn intersects(self, o: Self) -> bool {
        self.min.x < o.max.x && o.min.x < self.max.x && self.min.y < o.max.y && o.min.y < self.max.y
    }

    #[inline]
    pub fn intersect(self, o: Self) -> Self {
        Self {
            min: pos2(self.min.x.max(o.min.x), self.min.y.max(o.min.y)),
            max: pos2(self.max.x.min(o.max.x), self.max.y.min(o.max.y)),
        }
    }

    #[inline]
    pub fn shrink(self, v: f32) -> Self {
        self.shrink2(vec2(v, v))
    }

    #[inline]
    pub fn shrink2(self, v: Vec2) -> Self {
        let min = self.min + v;
        let max = self.max - v;
        Self {
            min,
            max: pos2(max.x.max(min.x), max.y.max(min.y)),
        }
    }

    #[inline]
    pub fn expand(self, v: f32) -> Self {
        self.expand2(vec2(v, v))
    }

    #[inline]
    pub fn expand2(self, v: Vec2) -> Self {
        Self {
            min: self.min - v,
            max: self.max + v,
        }
    }

    #[inline]
    pub fn translate(self, d: Vec2) -> Self {
        Self {
            min: self.min + d,
            max: self.max + d,
        }
    }

    #[inline]
    pub fn lerp_inside(self, t: Vec2) -> Pos2 {
        pos2(
            self.min.x + (self.max.x - self.min.x) * t.x,
            self.min.y + (self.max.y - self.min.y) * t.y,
        )
    }

    #[inline]
    pub fn clamp(self, p: Pos2) -> Pos2 {
        pos2(
            p.x.clamp(self.min.x, self.max.x),
            p.y.clamp(self.min.y, self.max.y),
        )
    }

    #[inline]
    pub fn set_width(&mut self, w: f32) {
        self.max.x = self.min.x + w.max(0.0);
    }

    #[inline]
    pub fn set_height(&mut self, h: f32) {
        self.max.y = self.min.y + h.max(0.0);
    }
}

/// Straight (non-premultiplied) sRGB color. Converted cleanly to linear/premultiplied when shading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color32 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color32 {
    pub const TRANSPARENT: Self = Self::from_rgba_unmultiplied(0, 0, 0, 0);
    pub const BLACK: Self = Self::from_rgb(0, 0, 0);
    pub const WHITE: Self = Self::from_rgb(255, 255, 255);

    #[inline]
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[inline]
    pub const fn from_rgb_additive(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0 }
    }

    #[inline]
    pub const fn from_rgba_unmultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn from_gray(l: u8) -> Self {
        Self::from_rgb(l, l, l)
    }

    #[inline]
    pub const fn from_white_alpha(a: u8) -> Self {
        Self {
            r: 255,
            g: 255,
            b: 255,
            a,
        }
    }

    #[inline]
    pub const fn from_black_alpha(a: u8) -> Self {
        Self {
            r: 0,
            g: 0,
            b: 0,
            a,
        }
    }

    #[inline]
    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    #[inline]
    pub fn a(self) -> u8 {
        self.a
    }

    #[inline]
    pub fn gamma_multiply(self, factor: f32) -> Self {
        let a = ((self.a as f32) * factor).round().clamp(0.0, 255.0) as u8;
        Self { a, ..self }
    }

    #[inline]
    pub fn lerp_to_gamma(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let lerp_ch = |a: u8, b: u8| -> u8 {
            (a as f32 + (b as f32 - a as f32) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            r: lerp_ch(self.r, other.r),
            g: lerp_ch(self.g, other.g),
            b: lerp_ch(self.b, other.b),
            a: lerp_ch(self.a, other.a),
        }
    }

    #[inline]
    pub fn to_normalized_f32(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }

    /// Approximate sRGB -> linear float conversion for WCAG luminance math.
    pub fn to_linear_rgba(self) -> [f32; 4] {
        let lin = |u: u8| -> f32 {
            let s = u as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        [lin(self.r), lin(self.g), lin(self.b), self.a as f32 / 255.0]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color32,
}

impl Stroke {
    pub const NONE: Self = Self {
        width: 0.0,
        color: Color32::TRANSPARENT,
    };

    #[inline]
    pub const fn new(width: f32, color: Color32) -> Self {
        Self { width, color }
    }
}

#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align2 {
    LEFT_CENTER,
    CENTER_CENTER,
    RIGHT_CENTER,
    LEFT_TOP,
    CENTER_TOP,
    RIGHT_TOP,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: Pos2,
    pub color: Color32,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub premultiplied: bool,
}

impl Mesh {
    #[inline]
    pub fn new_premultiplied() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            premultiplied: true,
        }
    }

    #[inline]
    pub fn colored_vertex(&mut self, pos: Pos2, color: Color32) {
        self.vertices.push(Vertex { pos, color });
    }

    #[inline]
    pub fn add_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.push(a);
        self.indices.push(b);
        self.indices.push(c);
    }

    pub fn add_colored_rect(&mut self, r: Rect, color: Color32) {
        if !r.is_positive() {
            return;
        }
        let b = self.vertices.len() as u32;
        self.colored_vertex(pos2(r.min.x, r.min.y), color);
        self.colored_vertex(pos2(r.max.x, r.min.y), color);
        self.colored_vertex(pos2(r.max.x, r.max.y), color);
        self.colored_vertex(pos2(r.min.x, r.max.y), color);
        self.add_triangle(b, b + 1, b + 2);
        self.add_triangle(b, b + 2, b + 3);
    }

    pub fn is_valid(&self) -> bool {
        let n = self.vertices.len() as u32;
        self.indices.len().is_multiple_of(3) && self.indices.iter().all(|&i| i < n)
    }
}
