use crate::engine::math::{Color32, Mesh, Rect};
use crate::engine::paint::{DrawCmd, DrawList, GlassCmd, Lens, SurfaceKind, TextureAsset};
use crate::engine::text::{AtlasRegion, TextEngine};
use cosmic_text::CacheKey;
use glow::HasContext;
use std::collections::HashMap;

const ATLAS_SIZE: i32 = 1024;
const PYRAMID_LEVELS: usize = 3;

struct TargetFbo {
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    w: i32,
    h: i32,
}

struct GlyphAtlas {
    tex_r8: glow::Texture,
    tex_rgba: glow::Texture,
    r8_x: i32,
    r8_y: i32,
    r8_row_h: i32,
    rgba_x: i32,
    rgba_y: i32,
    rgba_row_h: i32,
    entries: HashMap<CacheKey, AtlasRegion>,
}

pub struct GpuRenderer {
    mesh_prog: glow::Program,
    glyph_prog: glow::Program,
    image_prog: glow::Program,
    down_prog: glow::Program,
    up_prog: glow::Program,
    glass_prog: glow::Program,

    empty_vao: glow::VertexArray,
    stream_vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,

    scene: Option<TargetFbo>,
    scene_snap: Option<TargetFbo>,
    down: Vec<TargetFbo>,
    up: Vec<TargetFbo>,
    fb_size: [i32; 2],

    atlas: GlyphAtlas,
    badge_tex: Option<glow::Texture>,
}

impl GpuRenderer {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let mesh_prog = compile_program(
                gl,
                include_str!("shaders/mesh.vert"),
                include_str!("shaders/mesh.frag"),
            )?;
            let glyph_prog = compile_program(
                gl,
                include_str!("shaders/glyph.vert"),
                include_str!("shaders/glyph.frag"),
            )?;
            let image_prog = compile_program(
                gl,
                include_str!("shaders/image.vert"),
                include_str!("shaders/image.frag"),
            )?;
            let down_prog = compile_program(
                gl,
                include_str!("shaders/quad.vert"),
                include_str!("shaders/kawase_down.frag"),
            )?;
            let up_prog = compile_program(
                gl,
                include_str!("shaders/quad.vert"),
                include_str!("shaders/kawase_up.frag"),
            )?;
            let glass_prog = compile_program(
                gl,
                include_str!("shaders/quad.vert"),
                include_str!("shaders/glass_lens.frag"),
            )?;

            let empty_vao = gl.create_vertex_array()?;
            let stream_vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            let ebo = gl.create_buffer()?;

            let tex_r8 = create_atlas_tex(gl, glow::R8 as i32, glow::RED)?;
            let tex_rgba = create_atlas_tex(gl, glow::RGBA8 as i32, glow::RGBA)?;

            let badge_tex = load_badge_texture(gl);

            Ok(Self {
                mesh_prog,
                glyph_prog,
                image_prog,
                down_prog,
                up_prog,
                glass_prog,
                empty_vao,
                stream_vao,
                vbo,
                ebo,
                scene: None,
                scene_snap: None,
                down: Vec::new(),
                up: Vec::new(),
                fb_size: [0, 0],
                atlas: GlyphAtlas {
                    tex_r8,
                    tex_rgba,
                    r8_x: 1,
                    r8_y: 1,
                    r8_row_h: 0,
                    rgba_x: 1,
                    rgba_y: 1,
                    rgba_row_h: 0,
                    entries: HashMap::new(),
                },
                badge_tex,
            })
        }
    }

    unsafe fn ensure_targets(&mut self, gl: &glow::Context, w: i32, h: i32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.fb_size == [w, h] && self.scene.is_some() {
            return;
        }
        self.destroy_targets(gl);
        self.fb_size = [w, h];
        self.scene = create_fbo(gl, w, h).ok();
        self.scene_snap = create_fbo(gl, w, h).ok();
        let mut cur_w = w;
        let mut cur_h = h;
        for _ in 0..PYRAMID_LEVELS {
            cur_w = (cur_w / 2).max(1);
            cur_h = (cur_h / 2).max(1);
            if let Ok(t) = create_fbo(gl, cur_w, cur_h) {
                self.down.push(t);
            }
            if let Ok(t) = create_fbo(gl, cur_w, cur_h) {
                self.up.push(t);
            }
        }
    }

    unsafe fn destroy_targets(&mut self, gl: &glow::Context) {
        for slot in [&mut self.scene, &mut self.scene_snap] {
            if let Some(t) = slot.take() {
                gl.delete_texture(t.tex);
                gl.delete_framebuffer(t.fbo);
            }
        }
        for t in self.down.drain(..).chain(self.up.drain(..)) {
            gl.delete_texture(t.tex);
            gl.delete_framebuffer(t.fbo);
        }
    }

    unsafe fn rebuild_kawase(&self, gl: &glow::Context) {
        let Some(scene) = &self.scene else { return };
        let Some(snap) = &self.scene_snap else { return };
        if self.down.len() < PYRAMID_LEVELS || self.up.len() < PYRAMID_LEVELS {
            return;
        }
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);

        // Snapshot scene -> scene_snap so shaders never read from the active render target
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(scene.fbo));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(snap.fbo));
        gl.blit_framebuffer(
            0,
            0,
            scene.w,
            scene.h,
            0,
            0,
            snap.w,
            snap.h,
            glow::COLOR_BUFFER_BIT,
            glow::NEAREST,
        );

        gl.bind_vertex_array(Some(self.empty_vao));

        // Downsample the frozen scene.
        gl.use_program(Some(self.down_prog));
        let u_tex = gl.get_uniform_location(self.down_prog, "u_tex");
        let u_texel = gl.get_uniform_location(self.down_prog, "u_texel_size");
        let u_dst = gl.get_uniform_location(self.down_prog, "u_dst_size");
        gl.uniform_1_i32(u_tex.as_ref(), 0);
        gl.active_texture(glow::TEXTURE0);

        let mut src_tex = snap.tex;
        let mut src_w = snap.w;
        let mut src_h = snap.h;
        for target in &self.down {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
            gl.viewport(0, 0, target.w, target.h);
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
            gl.uniform_2_f32(u_texel.as_ref(), 1.0 / src_w as f32, 1.0 / src_h as f32);
            gl.uniform_2_f32(u_dst.as_ref(), target.w as f32, target.h as f32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            src_tex = target.tex;
            src_w = target.w;
            src_h = target.h;
        }

        // Upsample to half resolution.
        gl.use_program(Some(self.up_prog));
        let u_tex = gl.get_uniform_location(self.up_prog, "u_tex");
        let u_texel = gl.get_uniform_location(self.up_prog, "u_texel_size");
        let u_dst = gl.get_uniform_location(self.up_prog, "u_dst_size");
        gl.uniform_1_i32(u_tex.as_ref(), 0);

        src_tex = self.down[PYRAMID_LEVELS - 1].tex;
        src_w = self.down[PYRAMID_LEVELS - 1].w;
        src_h = self.down[PYRAMID_LEVELS - 1].h;
        for i in (0..PYRAMID_LEVELS - 1).rev() {
            let target = &self.up[i];
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
            gl.viewport(0, 0, target.w, target.h);
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
            gl.uniform_2_f32(u_texel.as_ref(), 1.0 / src_w as f32, 1.0 / src_h as f32);
            gl.uniform_2_f32(u_dst.as_ref(), target.w as f32, target.h as f32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            src_tex = target.tex;
            src_w = target.w;
            src_h = target.h;
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene.fbo));
        gl.viewport(0, 0, scene.w, scene.h);
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(windows)]
    pub(super) fn scene_framebuffer(&self) -> Option<glow::Framebuffer> {
        self.scene.as_ref().map(|s|s.fbo)
    }

    pub fn render(
        &mut self,
        gl: &glow::Context,
        fb_w: i32,
        fb_h: i32,
        scale: f32,
        clear_rgba: [f32; 4],
        list: &DrawList,
        text: &mut TextEngine,
    ) {
        if fb_w <= 0 || fb_h <= 0 {
            return;
        }
        unsafe {
            self.ensure_targets(gl, fb_w, fb_h);
            let Some(scene_fbo) = self.scene.as_ref().map(|s| s.fbo) else {
                return;
            };

            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene_fbo));
            gl.viewport(0, 0, fb_w, fb_h);
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(clear_rgba[0], clear_rgba[1], clear_rgba[2], clear_rgba[3]);
            gl.clear(glow::COLOR_BUFFER_BIT);

            let mut active_clip: Option<Rect> = None;

            for cmd in &list.cmds {
                match cmd {
                    DrawCmd::Clip(rect) => {
                        active_clip = *rect;
                        apply_scissor(gl, active_clip, fb_w, fb_h, scale);
                    }
                    DrawCmd::Mesh(mesh) => {
                        self.draw_mesh(gl, fb_w, fb_h, scale, mesh);
                    }
                    DrawCmd::Text(t) => {
                        self.draw_text(gl, fb_w, fb_h, scale, t, text);
                    }
                    DrawCmd::Image(img) => {
                        if img.asset == TextureAsset::AppBadge {
                            self.draw_badge(gl, fb_w, fb_h, scale, img.rect, img.tint);
                        }
                    }
                    DrawCmd::Glass(g) => {
                        self.draw_glass(gl, fb_w, fb_h, scale, active_clip, *g);
                        apply_scissor(gl, active_clip, fb_w, fb_h, scale);
                    }
                }
            }

            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(scene_fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            gl.blit_framebuffer(
                0,
                0,
                fb_w,
                fb_h,
                0,
                0,
                fb_w,
                fb_h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    /// Read rendered RGBA8 pixels from `scene_fbo` (top-to-bottom flipped for screenshots & optical checks).
    pub fn read_pixels(&self, gl: &glow::Context, fb_w: i32, fb_h: i32) -> Vec<u8> {
        let mut raw = vec![0u8; (fb_w * fb_h * 4) as usize];
        unsafe {
            if let Some(scene) = &self.scene {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(scene.fbo));
                gl.read_pixels(
                    0,
                    0,
                    fb_w,
                    fb_h,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(&mut raw),
                );
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            }
        }
        let stride = (fb_w * 4) as usize;
        let mut flipped = vec![0u8; raw.len()];
        for row in 0..fb_h as usize {
            let src = (fb_h as usize - 1 - row) * stride;
            let dst = row * stride;
            flipped[dst..dst + stride].copy_from_slice(&raw[src..src + stride]);
        }
        flipped
    }

    unsafe fn draw_mesh(&self, gl: &glow::Context, fb_w: i32, fb_h: i32, scale: f32, mesh: &Mesh) {
        if mesh.indices.is_empty() {
            return;
        }
        let mut verts = Vec::with_capacity(mesh.vertices.len() * 6);
        for v in &mesh.vertices {
            verts.push(v.pos.x * scale);
            verts.push(v.pos.y * scale);
            verts.push(v.color.r as f32 / 255.0);
            verts.push(v.color.g as f32 / 255.0);
            verts.push(v.color.b as f32 / 255.0);
            verts.push(v.color.a as f32 / 255.0);
        }

        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.use_program(Some(self.mesh_prog));
        let u_vp = gl.get_uniform_location(self.mesh_prog, "u_viewport_px");
        gl.uniform_2_f32(u_vp.as_ref(), fb_w as f32, fb_h as f32);
        let u_premult = gl.get_uniform_location(self.mesh_prog, "u_already_premultiplied");
        gl.uniform_1_f32(
            u_premult.as_ref(),
            if mesh.premultiplied { 1.0 } else { 0.0 },
        );

        gl.bind_vertex_array(Some(self.stream_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck_f32_bytes(&verts),
            glow::STREAM_DRAW,
        );
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ebo));
        gl.buffer_data_u8_slice(
            glow::ELEMENT_ARRAY_BUFFER,
            bytemuck_u32_bytes(&mesh.indices),
            glow::STREAM_DRAW,
        );
        let stride = 6 * 4;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 4, glow::FLOAT, false, stride, 8);
        gl.disable_vertex_attrib_array(2);

        gl.draw_elements(
            glow::TRIANGLES,
            mesh.indices.len() as i32,
            glow::UNSIGNED_INT,
            0,
        );
    }

    unsafe fn draw_badge(
        &self,
        gl: &glow::Context,
        fb_w: i32,
        fb_h: i32,
        scale: f32,
        rect: Rect,
        tint: Color32,
    ) {
        let Some(tex) = self.badge_tex else { return };
        let (x0, y0) = (rect.left() * scale, rect.top() * scale);
        let (x1, y1) = (rect.right() * scale, rect.bottom() * scale);
        let [r, g, b, a] = tint.to_normalized_f32();
        let verts: [f32; 32] = [
            x0, y0, 0.0, 0.0, r, g, b, a, x1, y0, 1.0, 0.0, r, g, b, a, x1, y1, 1.0, 1.0, r, g, b,
            a, x0, y1, 0.0, 1.0, r, g, b, a,
        ];
        let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];

        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.use_program(Some(self.image_prog));
        let u_vp = gl.get_uniform_location(self.image_prog, "u_viewport_px");
        let u_tex = gl.get_uniform_location(self.image_prog, "u_tex");
        gl.uniform_2_f32(u_vp.as_ref(), fb_w as f32, fb_h as f32);
        gl.uniform_1_i32(u_tex.as_ref(), 0);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));

        upload_and_draw_textured(gl, self.stream_vao, self.vbo, self.ebo, &verts, &indices);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }

    unsafe fn draw_text(
        &mut self,
        gl: &glow::Context,
        fb_w: i32,
        fb_h: i32,
        scale: f32,
        cmd: &crate::engine::paint::TextCmd,
        text: &mut TextEngine,
    ) {
        let (_, glyphs) = text.layout_glyphs(
            &cmd.text,
            cmd.anchor,
            cmd.align,
            cmd.spec,
            cmd.max_width,
            scale,
        );
        if glyphs.is_empty() {
            return;
        }
        let [cr, cg, cb, ca] = cmd.color.to_normalized_f32();
        let mut r8_verts = Vec::new();
        let mut r8_idx = Vec::new();
        let mut rgba_verts = Vec::new();
        let mut rgba_idx = Vec::new();

        for (ck, gx, gy) in glyphs {
            let region = if let Some(reg) = self.atlas.entries.get(&ck).copied() {
                reg
            } else if let Some((left, top, w, h, is_color, data)) = text.rasterize(ck) {
                let reg = self.pack_glyph(gl, left, top, w, h, is_color, &data);
                self.atlas.entries.insert(ck, reg);
                reg
            } else {
                continue;
            };
            if region.w == 0 || region.h == 0 {
                continue;
            }
            let x0 = (gx + region.left) as f32;
            let y0 = (gy - region.top) as f32;
            let x1 = x0 + region.w as f32;
            let y1 = y0 + region.h as f32;
            let (u0, v0, u1, v1) = (region.u0, region.v0, region.u1, region.v1);
            let (verts, idx, col) = if region.is_color {
                (&mut rgba_verts, &mut rgba_idx, [1.0, 1.0, 1.0, ca])
            } else {
                (&mut r8_verts, &mut r8_idx, [cr, cg, cb, ca])
            };
            let base = (verts.len() / 8) as u32;
            verts.extend_from_slice(&[
                x0, y0, u0, v0, col[0], col[1], col[2], col[3], x1, y0, u1, v0, col[0], col[1],
                col[2], col[3], x1, y1, u1, v1, col[0], col[1], col[2], col[3], x0, y1, u0, v1,
                col[0], col[1], col[2], col[3],
            ]);
            idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }

        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.use_program(Some(self.glyph_prog));
        let u_vp = gl.get_uniform_location(self.glyph_prog, "u_viewport_px");
        let u_atlas = gl.get_uniform_location(self.glyph_prog, "u_atlas");
        let u_col = gl.get_uniform_location(self.glyph_prog, "u_is_color");
        gl.uniform_2_f32(u_vp.as_ref(), fb_w as f32, fb_h as f32);
        gl.uniform_1_i32(u_atlas.as_ref(), 0);
        gl.active_texture(glow::TEXTURE0);

        if !r8_idx.is_empty() {
            gl.uniform_1_f32(u_col.as_ref(), 0.0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas.tex_r8));
            upload_and_draw_textured(gl, self.stream_vao, self.vbo, self.ebo, &r8_verts, &r8_idx);
        }
        if !rgba_idx.is_empty() {
            gl.uniform_1_f32(u_col.as_ref(), 1.0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas.tex_rgba));
            upload_and_draw_textured(
                gl,
                self.stream_vao,
                self.vbo,
                self.ebo,
                &rgba_verts,
                &rgba_idx,
            );
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn pack_glyph(
        &mut self,
        gl: &glow::Context,
        left: i32,
        top: i32,
        w: u32,
        h: u32,
        is_color: bool,
        data: &[u8],
    ) -> AtlasRegion {
        if w == 0 || h == 0 || w as i32 > ATLAS_SIZE - 2 || h as i32 > ATLAS_SIZE - 2 {
            return AtlasRegion {
                u0: 0.0,
                v0: 0.0,
                u1: 0.0,
                v1: 0.0,
                left,
                top,
                w: 0,
                h: 0,
                is_color,
            };
        }
        let wi = w as i32;
        let hi = h as i32;
        let (tex, cur_x, cur_y, row_h, format) = if is_color {
            (
                self.atlas.tex_rgba,
                &mut self.atlas.rgba_x,
                &mut self.atlas.rgba_y,
                &mut self.atlas.rgba_row_h,
                glow::RGBA,
            )
        } else {
            (
                self.atlas.tex_r8,
                &mut self.atlas.r8_x,
                &mut self.atlas.r8_y,
                &mut self.atlas.r8_row_h,
                glow::RED,
            )
        };

        if *cur_x + wi + 1 >= ATLAS_SIZE {
            *cur_x = 1;
            *cur_y += *row_h + 1;
            *row_h = 0;
        }
        if *cur_y + hi + 1 >= ATLAS_SIZE {
            // Simple clean reset when 1024x1024 shelf fills across tab churn.
            *cur_x = 1;
            *cur_y = 1;
            *row_h = 0;
            self.atlas.entries.clear();
        }
        let px = *cur_x;
        let py = *cur_y;
        *cur_x += wi + 1;
        *row_h = (*row_h).max(hi);

        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            px,
            py,
            wi,
            hi,
            format,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(data),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);

        let inv = 1.0 / ATLAS_SIZE as f32;
        AtlasRegion {
            u0: px as f32 * inv,
            v0: py as f32 * inv,
            u1: (px + wi) as f32 * inv,
            v1: (py + hi) as f32 * inv,
            left,
            top,
            w,
            h,
            is_color,
        }
    }

    unsafe fn draw_glass(
        &self,
        gl: &glow::Context,
        fb_w: i32,
        fb_h: i32,
        scale: f32,
        active_clip: Option<Rect>,
        cmd: GlassCmd,
    ) {
        let Some(snap) = &self.scene_snap else { return };
        let frost = matches!(cmd.kind, SurfaceKind::Sheet | SurfaceKind::Card)
            && self.down.len() == PYRAMID_LEVELS && self.up.len() == PYRAMID_LEVELS;
        let pad = if frost { 16. } else { 9. };
        let mut box_rect = cmd.rect.expand(pad);
        if let Some((nr, k)) = cmd.merge_neighbor {
            let expanded = nr.expand(pad + k);
            box_rect = Rect::from_min_max(
                crate::engine::math::pos2(
                    box_rect.min.x.min(expanded.min.x),
                    box_rect.min.y.min(expanded.min.y),
                ),
                crate::engine::math::pos2(
                    box_rect.max.x.max(expanded.max.x),
                    box_rect.max.y.max(expanded.max.y),
                ),
            );
        }
        let sample_rect=box_rect;
        if let Some(clip) = active_clip {
            box_rect = box_rect.intersect(clip);
        }
        if !box_rect.is_positive() {
            return;
        }
        // A control needs the sharp pixels drawn immediately before it,
        // including small LED sources. Only backdrop panels need a blur pass.
        if frost {
            self.rebuild_kawase(gl);
        } else {
            let x = (sample_rect.left() * scale).floor().clamp(0.,fb_w as f32) as i32;
            let y = fb_h - (sample_rect.bottom() * scale).ceil().clamp(0.,fb_h as f32) as i32;
            let w = (sample_rect.right() * scale).ceil().clamp(0.,fb_w as f32) as i32 - x;
            let h = fb_h - (sample_rect.top() * scale).floor().clamp(0.,fb_h as f32) as i32 - y;
            if w <= 0 || h <= 0 { return; }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(snap.tex));
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D,0,x,y,x,y,w,h);
        }
        apply_scissor(gl, Some(box_rect), fb_w, fb_h, scale);

        let lens=Lens::new(cmd.kind,cmd.rect.width().min(cmd.rect.height()));
        let center = cmd.rect.center();
        let half = cmd.rect.size() * 0.5;
        let ptr = cmd
            .pointer
            .map(|p| (p.x - center.x, -(p.y - center.y)))
            .unwrap_or((-10000.0, -10000.0));
        let (nb_dx, nb_dy, nb_hw, nb_hh, nb_k, nb_has) = match cmd.merge_neighbor {
            Some((nr, k)) => (
                nr.center().x - center.x,
                -(nr.center().y - center.y),
                nr.width() * 0.5,
                nr.height() * 0.5,
                k,
                1.0_f32,
            ),
            None => (0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        };

        gl.use_program(Some(self.glass_prog));
        gl.bind_vertex_array(Some(self.empty_vao));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(snap.tex));
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(if frost { self.up[0].tex } else { snap.tex }));

        gl.uniform_1_i32(
            gl.get_uniform_location(self.glass_prog, "u_scene").as_ref(),
            0,
        );
        gl.uniform_1_i32(
            gl.get_uniform_location(self.glass_prog, "u_kawase")
                .as_ref(),
            1,
        );
        gl.uniform_2_f32(
            gl.get_uniform_location(self.glass_prog, "u_fb_px").as_ref(),
            fb_w as f32,
            fb_h as f32,
        );
        gl.uniform_4_f32(
            gl.get_uniform_location(self.glass_prog, "u_bounds")
                .as_ref(),
            center.x * scale,
            fb_h as f32 - center.y * scale,
            half.x,
            half.y,
        );
        gl.uniform_4_f32(
            gl.get_uniform_location(self.glass_prog, "u_shape").as_ref(),
            cmd.radius,
            scale,
            cmd.squircle_exp,
            0.0,
        );
        gl.uniform_4_f32(
            gl.get_uniform_location(self.glass_prog, "u_pointer")
                .as_ref(),
            ptr.0,
            ptr.1,
            nb_k,
            nb_has,
        );
        gl.uniform_4_f32(
            gl.get_uniform_location(self.glass_prog, "u_neighbor")
                .as_ref(),
            nb_dx,
            nb_dy,
            nb_hw,
            nb_hh,
        );
        gl.uniform_4_f32(
            gl.get_uniform_location(self.glass_prog, "u_optics").as_ref(),
            lens.bevel,lens.thickness,Lens::IOR,if cmd.dark {1.} else {0.},
        );
        gl.uniform_4_f32(
            gl.get_uniform_location(self.glass_prog, "u_surface").as_ref(),
            cmd.luster.clamp(0.,1.),if frost {1.} else {0.},
            if cmd.kind.is_control() {1.} else {0.},
            if cmd.kind==SurfaceKind::Droplet {1.} else {0.},
        );
        // The shader returns the composited premultiplied pixel once.
        gl.disable(glow::BLEND);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            self.destroy_targets(gl);
            gl.delete_texture(self.atlas.tex_r8);
            gl.delete_texture(self.atlas.tex_rgba);
            if let Some(t) = self.badge_tex.take() {
                gl.delete_texture(t);
            }
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ebo);
            gl.delete_vertex_array(self.empty_vao);
            gl.delete_vertex_array(self.stream_vao);
            for p in [
                self.mesh_prog,
                self.glyph_prog,
                self.image_prog,
                self.down_prog,
                self.up_prog,
                self.glass_prog,
            ] {
                gl.delete_program(p);
            }
        }
    }
}

unsafe fn apply_scissor(gl: &glow::Context, clip: Option<Rect>, fb_w: i32, fb_h: i32, scale: f32) {
    if let Some(r) = clip {
        gl.enable(glow::SCISSOR_TEST);
        let x0 = (r.left() * scale).floor().clamp(0.0, fb_w as f32) as i32;
        let x1 = (r.right() * scale).ceil().clamp(0.0, fb_w as f32) as i32;
        let y_top = (r.top() * scale).floor().clamp(0.0, fb_h as f32) as i32;
        let y_bot = (r.bottom() * scale).ceil().clamp(0.0, fb_h as f32) as i32;
        gl.scissor(
            x0,
            (fb_h - y_bot).max(0),
            (x1 - x0).max(0),
            (y_bot - y_top).max(0),
        );
    } else {
        gl.disable(glow::SCISSOR_TEST);
    }
}

unsafe fn upload_and_draw_textured(
    gl: &glow::Context,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    verts: &[f32],
    indices: &[u32],
) {
    gl.bind_vertex_array(Some(vao));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    gl.buffer_data_u8_slice(
        glow::ARRAY_BUFFER,
        bytemuck_f32_bytes(verts),
        glow::STREAM_DRAW,
    );
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
    gl.buffer_data_u8_slice(
        glow::ELEMENT_ARRAY_BUFFER,
        bytemuck_u32_bytes(indices),
        glow::STREAM_DRAW,
    );
    let stride = 8 * 4;
    gl.enable_vertex_attrib_array(0);
    gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
    gl.enable_vertex_attrib_array(1);
    gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 8);
    gl.enable_vertex_attrib_array(2);
    gl.vertex_attrib_pointer_f32(2, 4, glow::FLOAT, false, stride, 16);
    gl.draw_elements(glow::TRIANGLES, indices.len() as i32, glow::UNSIGNED_INT, 0);
}

unsafe fn create_fbo(gl: &glow::Context, w: i32, h: i32) -> Result<TargetFbo, String> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        w,
        h,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        None,
    );
    for p in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::LINEAR as i32);
    }
    for p in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::CLAMP_TO_EDGE as i32);
    }
    let fbo = gl.create_framebuffer()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(tex),
        0,
    );
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    gl.bind_texture(glow::TEXTURE_2D, None);
    Ok(TargetFbo { fbo, tex, w, h })
}

unsafe fn create_atlas_tex(
    gl: &glow::Context,
    internal: i32,
    format: u32,
) -> Result<glow::Texture, String> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        internal,
        ATLAS_SIZE,
        ATLAS_SIZE,
        0,
        format,
        glow::UNSIGNED_BYTE,
        None,
    );
    for p in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::NEAREST as i32);
    }
    for p in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::CLAMP_TO_EDGE as i32);
    }
    gl.bind_texture(glow::TEXTURE_2D, None);
    Ok(tex)
}

unsafe fn load_badge_texture(gl: &glow::Context) -> Option<glow::Texture> {
    let bytes = include_bytes!("../../../assets/icons/ajazz-ak820-max.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let tex = gl.create_texture().ok()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        w as i32,
        h as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        Some(img.as_raw().as_slice()),
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR_MIPMAP_LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_S,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_T,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.generate_mipmap(glow::TEXTURE_2D);
    gl.bind_texture(glow::TEXTURE_2D, None);
    Some(tex)
}

unsafe fn compile_program(
    gl: &glow::Context,
    vert_src: &str,
    frag_src: &str,
) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    let mut shaders = Vec::with_capacity(2);
    for (kind, src) in [
        (glow::VERTEX_SHADER, vert_src),
        (glow::FRAGMENT_SHADER, frag_src),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, src);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let err = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            for s in shaders {
                gl.delete_shader(s);
            }
            gl.delete_program(program);
            return Err(err);
        }
        gl.attach_shader(program, shader);
        shaders.push(shader);
    }
    gl.link_program(program);
    for s in shaders {
        gl.delete_shader(s);
    }
    if gl.get_program_link_status(program) {
        Ok(program)
    } else {
        let err = gl.get_program_info_log(program);
        gl.delete_program(program);
        Err(err)
    }
}

fn bytemuck_f32_bytes(slice: &[f32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr() as *const u8, std::mem::size_of_val(slice)) }
}

fn bytemuck_u32_bytes(slice: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr() as *const u8, std::mem::size_of_val(slice)) }
}
