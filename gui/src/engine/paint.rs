use crate::engine::math::{pos2, vec2, Align2, Color32, Mesh, Pos2, Rect, Stroke};
use crate::engine::text::FontSpec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    /// Floating main panes (`Sidebar`, `Inspector`) over OS blur + workspace glow
    Sheet,
    /// Floating stadium toolbar / transport / heading pills
    Pill,
    /// Subtle workspace cards (`Spectrum`, `Key selection`, `Device specs`)
    Card,
    /// Active navigation and primary actions.
    Selection,
    /// A destructive action. Only the label is colored on clear glass.
    Destructive,
    /// Clear buttons and dropdown triggers.
    Button,
    /// Moving selection inside a segmented control.
    Segment,
    /// Toggle and slider thumbs.
    Droplet,
}

impl SurfaceKind {
    pub fn is_control(self) -> bool {
        matches!(self, Self::Selection | Self::Destructive | Self::Button | Self::Segment | Self::Droplet)
    }
}

/// Optical distances in logical points. Both the native compositor and
/// the GL shader use the same curvature and index of refraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub bevel: f32,
    pub thickness: f32,
}

impl Lens {
    pub const IOR: f32 = 1.48;

    pub fn new(kind: SurfaceKind, height: f32) -> Self {
        let (bevel, thickness): (f32, f32) = match kind {
            SurfaceKind::Sheet => (12., 22.),
            SurfaceKind::Card | SurfaceKind::Pill => (8., 16.),
            SurfaceKind::Selection | SurfaceKind::Destructive => (8., 19.),
            SurfaceKind::Button => (7., 16.),
            SurfaceKind::Segment => (5., 12.),
            SurfaceKind::Droplet => (4., 9.),
        };
        Self {
            bevel: bevel.min(height * 0.32),
            thickness: thickness.min(height * 0.64),
        }
    }

    // Lateral travel of a normally incident ray through the curved edge.
    pub fn offset(self, depth: f32) -> f32 {
        let t = (1. - depth / self.bevel).clamp(0., 1.);
        let sine = 0.97 * t * t * (3. - 2. * t);
        let angle = sine.asin() - (sine / Self::IOR).asin();
        self.thickness * angle.tan()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GlassCmd {
    pub rect: Rect,
    pub radius: f32,
    pub squircle_exp: f32,
    pub kind: SurfaceKind,
    pub dark: bool,
    pub luster: f32,
    pub pointer: Option<Pos2>,
    pub merge_neighbor: Option<(Rect, f32)>,
}

#[derive(Clone, Debug)]
pub struct TextCmd {
    pub text: String,
    pub anchor: Pos2,
    pub align: Align2,
    pub spec: FontSpec,
    pub color: Color32,
    pub max_width: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureAsset {
    AppBadge,
}

#[derive(Clone, Debug)]
pub struct ImageCmd {
    pub asset: TextureAsset,
    pub rect: Rect,
    pub uv: Rect,
    pub tint: Color32,
}

#[derive(Clone, Debug)]
pub enum DrawCmd {
    Clip(Option<Rect>),
    Mesh(Mesh),
    Glass(GlassCmd),
    Text(TextCmd),
    Image(ImageCmd),
}

/// Immediate painter API used across shell, canvas, keycaps, board editor, and PartyView.
#[derive(Clone, Debug)]
pub struct DrawList {
    pub cmds: Vec<DrawCmd>,
    clip_stack: Vec<Rect>,
    mesh_buf: Mesh,
}

impl Default for DrawList {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawList {
    pub fn new() -> Self {
        Self {
            cmds: Vec::with_capacity(256),
            clip_stack: Vec::new(),
            mesh_buf: Mesh::default(),
        }
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
        self.clip_stack.clear();
        self.mesh_buf.vertices.clear();
        self.mesh_buf.indices.clear();
    }

    fn flush_mesh(&mut self) {
        if !self.mesh_buf.indices.is_empty() {
            let mut flushed = Mesh::default();
            std::mem::swap(&mut flushed, &mut self.mesh_buf);
            self.cmds.push(DrawCmd::Mesh(flushed));
        }
    }

    pub fn clip_rect(&self) -> Rect {
        self.clip_stack
            .last()
            .copied()
            .unwrap_or(Rect::from_min_size(
                pos2(-100000.0, -100000.0),
                vec2(200000.0, 200000.0),
            ))
    }

    pub fn push_clip(&mut self, rect: Rect) {
        self.flush_mesh();
        let combined = match self.clip_stack.last() {
            Some(&top) => top.intersect(rect),
            None => rect,
        };
        self.clip_stack.push(combined);
        self.cmds.push(DrawCmd::Clip(Some(combined)));
    }

    pub fn pop_clip(&mut self) {
        self.flush_mesh();
        self.clip_stack.pop();
        self.cmds
            .push(DrawCmd::Clip(self.clip_stack.last().copied()));
    }

    pub fn add_mesh(&mut self, mesh: Mesh) {
        if mesh.indices.is_empty() {
            return;
        }
        if !self.mesh_buf.indices.is_empty() && self.mesh_buf.premultiplied != mesh.premultiplied {
            self.flush_mesh();
        }
        self.mesh_buf.premultiplied = mesh.premultiplied;
        let base = self.mesh_buf.vertices.len() as u32;
        self.mesh_buf.vertices.extend_from_slice(&mesh.vertices);
        self.mesh_buf
            .indices
            .extend(mesh.indices.iter().map(|&i| i + base));
    }

    pub fn glass(&mut self, cmd: GlassCmd) {
        if !cmd.rect.is_positive() {
            return;
        }
        if let Some(top) = self.clip_stack.last() {
            if !top.intersects(cmd.rect.expand(24.0)) {
                return;
            }
        }
        self.flush_mesh();
        self.cmds.push(DrawCmd::Glass(cmd));
    }

    pub fn text(
        &mut self,
        anchor: Pos2,
        align: Align2,
        text: impl Into<String>,
        spec: FontSpec,
        color: Color32,
    ) {
        self.flush_mesh();
        self.cmds.push(DrawCmd::Text(TextCmd {
            text: text.into(),
            anchor,
            align,
            spec,
            color,
            max_width: None,
        }));
    }

    pub fn text_wrapped(
        &mut self,
        anchor: Pos2,
        align: Align2,
        text: impl Into<String>,
        spec: FontSpec,
        color: Color32,
        max_width: f32,
    ) {
        self.flush_mesh();
        self.cmds.push(DrawCmd::Text(TextCmd {
            text: text.into(),
            anchor,
            align,
            spec,
            color,
            max_width: Some(max_width),
        }));
    }

    pub fn image(&mut self, asset: TextureAsset, rect: Rect, tint: Color32) {
        self.flush_mesh();
        self.cmds.push(DrawCmd::Image(ImageCmd {
            asset,
            rect,
            uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        }));
    }

    pub fn finish(&mut self) {
        self.flush_mesh();
    }

    pub fn rect_filled(&mut self, r: Rect, radius: f32, fill: Color32) {
        if fill.a == 0 || !r.is_positive() {
            return;
        }
        let rad = radius.clamp(0.0, (r.width().min(r.height())) * 0.5);
        if rad <= 0.35 {
            let b = self.mesh_buf.vertices.len() as u32;
            for p in [
                pos2(r.left(), r.top()),
                pos2(r.right(), r.top()),
                pos2(r.right(), r.bottom()),
                pos2(r.left(), r.bottom()),
            ] {
                self.mesh_buf.colored_vertex(p, fill);
            }
            self.mesh_buf.add_triangle(b, b + 1, b + 2);
            self.mesh_buf.add_triangle(b, b + 2, b + 3);
            return;
        }
        let mut pts = Vec::with_capacity(28);
        let segs = 6usize;
        let corners = [
            (pos2(r.right() - rad, r.bottom() - rad), 0.0_f32),
            (
                pos2(r.left() + rad, r.bottom() - rad),
                std::f32::consts::FRAC_PI_2,
            ),
            (pos2(r.left() + rad, r.top() + rad), std::f32::consts::PI),
            (
                pos2(r.right() - rad, r.top() + rad),
                3.0 * std::f32::consts::FRAC_PI_2,
            ),
        ];
        for (c, start) in corners {
            for s in 0..=segs {
                let a = start + (s as f32 / segs as f32) * std::f32::consts::FRAC_PI_2;
                pts.push(c + vec2(a.cos(), a.sin()) * rad);
            }
        }
        self.convex_polygon(&pts, fill, Stroke::NONE);
    }

    pub fn rect_stroke(&mut self, r: Rect, radius: f32, stroke: Stroke) {
        if stroke.width <= 0.0 || stroke.color.a == 0 || !r.is_positive() {
            return;
        }
        let rad = radius.clamp(0.0, (r.width().min(r.height())) * 0.5);
        let mut pts = Vec::with_capacity(29);
        if rad <= 0.35 {
            pts.push(pos2(r.left(), r.top()));
            pts.push(pos2(r.right(), r.top()));
            pts.push(pos2(r.right(), r.bottom()));
            pts.push(pos2(r.left(), r.bottom()));
            pts.push(pos2(r.left(), r.top()));
        } else {
            let segs = 6usize;
            let corners = [
                (pos2(r.right() - rad, r.bottom() - rad), 0.0_f32),
                (
                    pos2(r.left() + rad, r.bottom() - rad),
                    std::f32::consts::FRAC_PI_2,
                ),
                (pos2(r.left() + rad, r.top() + rad), std::f32::consts::PI),
                (
                    pos2(r.right() - rad, r.top() + rad),
                    3.0 * std::f32::consts::FRAC_PI_2,
                ),
            ];
            for (c, start) in corners {
                for s in 0..=segs {
                    let a = start + (s as f32 / segs as f32) * std::f32::consts::FRAC_PI_2;
                    pts.push(c + vec2(a.cos(), a.sin()) * rad);
                }
            }
            pts.push(pts[0]);
        }
        self.polyline(&pts, stroke);
    }

    pub fn rect(&mut self, r: Rect, radius: f32, fill: Color32, stroke: Stroke) {
        self.rect_filled(r, radius, fill);
        self.rect_stroke(r, radius, stroke);
    }

    /// Multi-ring smooth alpha falloff replacing egui RectShape::with_blur_width for desk LED glow.
    pub fn rect_blur(&mut self, r: Rect, radius: f32, fill: Color32, blur_width: f32) {
        if fill.a == 0 || !r.is_positive() {
            return;
        }
        let rings = 6usize;
        let step_a = fill.a as f32 / (rings as f32 * 0.55);
        for i in 0..rings {
            let t = i as f32 / (rings - 1) as f32;
            let expand = blur_width * 0.45 * t;
            let falloff = (1.0 - t).powf(1.55);
            let a = (step_a * falloff * 0.42).round().clamp(1.0, 255.0) as u8;
            self.rect_filled(
                r.expand(expand),
                radius + expand * 0.65,
                Color32::from_rgba_unmultiplied(fill.r, fill.g, fill.b, a),
            );
        }
    }

    pub fn circle_filled(&mut self, center: Pos2, radius: f32, fill: Color32) {
        if fill.a == 0 || radius <= 0.1 {
            return;
        }
        let segs = ((radius * 1.3).round() as usize).clamp(16, 48);
        let base = self.mesh_buf.vertices.len() as u32;
        self.mesh_buf.colored_vertex(center, fill);
        for i in 0..=segs {
            let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
            self.mesh_buf
                .colored_vertex(center + vec2(a.cos(), a.sin()) * radius, fill);
            if i > 0 {
                self.mesh_buf
                    .add_triangle(base, base + i as u32, base + i as u32 + 1);
            }
        }
    }

    pub fn circle_stroke(&mut self, center: Pos2, radius: f32, stroke: Stroke) {
        if stroke.width <= 0.0 || stroke.color.a == 0 || radius <= 0.1 {
            return;
        }
        let segs = ((radius * 1.4).round() as usize).clamp(20, 56);
        let mut pts = Vec::with_capacity(segs + 1);
        for i in 0..=segs {
            let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
            pts.push(center + vec2(a.cos(), a.sin()) * radius);
        }
        self.polyline(&pts, stroke);
    }

    pub fn line_segment(&mut self, pts: [Pos2; 2], stroke: Stroke) {
        if stroke.width <= 0.0 || stroke.color.a == 0 {
            return;
        }
        let d = pts[1] - pts[0];
        let len = d.length();
        if len <= 1e-4 {
            return;
        }
        let n = d.rot90() * (stroke.width * 0.5 / len);
        let b = self.mesh_buf.vertices.len() as u32;
        self.mesh_buf.colored_vertex(pts[0] + n, stroke.color);
        self.mesh_buf.colored_vertex(pts[0] - n, stroke.color);
        self.mesh_buf.colored_vertex(pts[1] - n, stroke.color);
        self.mesh_buf.colored_vertex(pts[1] + n, stroke.color);
        self.mesh_buf.add_triangle(b, b + 1, b + 2);
        self.mesh_buf.add_triangle(b, b + 2, b + 3);
    }

    pub fn polyline(&mut self, pts: &[Pos2], stroke: Stroke) {
        if pts.len() < 2 || stroke.width <= 0.0 || stroke.color.a == 0 {
            return;
        }
        let hw = stroke.width * 0.5;
        let closed = pts
            .first()
            .is_some_and(|a| pts.last().is_some_and(|b| a.distance(*b) < 0.01));
        for i in 0..pts.len() - 1 {
            let a = pts[i];
            let b = pts[i + 1];
            let d = b - a;
            let len = d.length();
            if len <= 1e-4 {
                continue;
            }
            let n = d.rot90() * (hw / len);
            let base = self.mesh_buf.vertices.len() as u32;
            self.mesh_buf.colored_vertex(a + n, stroke.color);
            self.mesh_buf.colored_vertex(a - n, stroke.color);
            self.mesh_buf.colored_vertex(b - n, stroke.color);
            self.mesh_buf.colored_vertex(b + n, stroke.color);
            self.mesh_buf.add_triangle(base, base + 1, base + 2);
            self.mesh_buf.add_triangle(base, base + 2, base + 3);
            if i > 0 || closed {
                self.circle_filled(a, hw, stroke.color);
            }
        }
        if !closed && stroke.width >= 1.1 {
            self.circle_filled(pts[0], hw, stroke.color);
            self.circle_filled(*pts.last().unwrap(), hw, stroke.color);
        }
    }

    pub fn hline(&mut self, x: std::ops::RangeInclusive<f32>, y: f32, stroke: Stroke) {
        self.line_segment([pos2(*x.start(), y), pos2(*x.end(), y)], stroke);
    }

    pub fn vline(&mut self, x: f32, y: std::ops::RangeInclusive<f32>, stroke: Stroke) {
        self.line_segment([pos2(x, *y.start()), pos2(x, *y.end())], stroke);
    }

    pub fn convex_polygon(&mut self, pts: &[Pos2], fill: Color32, stroke: Stroke) {
        if pts.len() >= 3 && fill.a > 0 {
            let base = self.mesh_buf.vertices.len() as u32;
            for &p in pts {
                self.mesh_buf.colored_vertex(p, fill);
            }
            for i in 1..pts.len() - 1 {
                self.mesh_buf
                    .add_triangle(base, base + i as u32, base + i as u32 + 1);
            }
        }
        if stroke.width > 0.0 && stroke.color.a > 0 && pts.len() >= 2 {
            let mut ring = pts.to_vec();
            ring.push(pts[0]);
            self.polyline(&ring, stroke);
        }
    }
}
