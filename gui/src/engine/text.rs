use crate::engine::math::{pos2, vec2, Align2, Pos2, Vec2};
use cosmic_text::{
    fontdb, Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, Metrics,
    Shaping, SwashCache, SwashContent, Weight, Wrap,
};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontRole {
    Hero,
    Title,
    Section,
    Label,
    Body,
    Caption,
    Tabular,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSpec {
    pub size: f32,
    pub role: FontRole,
}

impl FontSpec {
    pub const fn new(size: f32, role: FontRole) -> Self {
        Self { size, role }
    }
    pub const fn hero(size: f32) -> Self {
        Self::new(size, FontRole::Hero)
    }
    pub const fn title(size: f32) -> Self {
        Self::new(size, FontRole::Title)
    }
    pub const fn section(size: f32) -> Self {
        Self::new(size, FontRole::Section)
    }
    pub const fn label(size: f32) -> Self {
        Self::new(size, FontRole::Label)
    }
    pub const fn body(size: f32) -> Self {
        Self::new(size, FontRole::Body)
    }
    pub const fn caption(size: f32) -> Self {
        Self::new(size, FontRole::Caption)
    }
    pub const fn tabular(size: f32) -> Self {
        Self::new(size, FontRole::Tabular)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtlasRegion {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub left: i32,
    pub top: i32,
    pub w: u32,
    pub h: u32,
    pub is_color: bool,
}

struct CachedBuffer {
    last_used_frame: u64,
    buffer: Buffer,
    width: f32,
    height: f32,
}

pub struct TextEngine {
    pub font_system: FontSystem,
    pub swash_cache: SwashCache,
    primary_family: String,
    shape_cache: HashMap<u64, CachedBuffer>,
    frame_idx: u64,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../../../assets/fonts/InterVariable.ttf").to_vec());
        db.load_font_data(include_bytes!("../../../assets/fonts/NotoSans.ttf").to_vec());
        db.load_system_fonts();

        let primary_family = db
            .faces()
            .find(|f| {
                f.families.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("Inter Variable")
                        || name.eq_ignore_ascii_case("Inter")
                })
            })
            .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
            .unwrap_or_else(|| "SansSerif".to_string());
        if primary_family != "SansSerif" {
            db.set_sans_serif_family(&primary_family);
        }

        let font_system = FontSystem::new_with_locale_and_db("en-US".to_string(), db);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            primary_family,
            shape_cache: HashMap::new(),
            frame_idx: 0,
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame_idx = self.frame_idx.wrapping_add(1);
        if self.frame_idx.is_multiple_of(240) && self.shape_cache.len() > 256 {
            let cutoff = self.frame_idx.saturating_sub(180);
            self.shape_cache.retain(|_, v| v.last_used_frame >= cutoff);
        }
    }

    fn build_attrs(primary_family: &str, spec: FontSpec) -> Attrs<'_> {
        let mut features = FontFeatures::new();
        features
            .enable(FeatureTag::KERNING)
            .enable(FeatureTag::STANDARD_LIGATURES)
            .enable(FeatureTag::CONTEXTUAL_ALTERNATES);

        let (weight, tracking) = match spec.role {
            FontRole::Hero => (Weight::BOLD, -0.024),
            FontRole::Title => (Weight::SEMIBOLD, -0.018),
            FontRole::Section => (Weight::SEMIBOLD, -0.010),
            FontRole::Label => (Weight::MEDIUM, -0.004),
            FontRole::Body => (Weight::NORMAL, 0.0),
            FontRole::Caption => (Weight::NORMAL, 0.012),
            FontRole::Tabular => {
                features.enable(FeatureTag::new(b"tnum"));
                (Weight::SEMIBOLD, 0.004)
            }
        };
        let family = if primary_family == "SansSerif" {
            Family::SansSerif
        } else {
            Family::Name(primary_family)
        };
        Attrs::new()
            .family(family)
            .weight(weight)
            .letter_spacing(tracking)
            .font_features(features)
    }

    fn buffer_key(text: &str, spec: FontSpec, max_w: Option<f32>) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        (spec.size * 100.0).round().to_bits().hash(&mut h);
        spec.role.hash(&mut h);
        max_w.map(|w| (w * 2.0).round() as i32).hash(&mut h);
        h.finish()
    }

    fn get_or_shape(&mut self, text: &str, spec: FontSpec, max_w: Option<f32>) -> u64 {
        let key = Self::buffer_key(text, spec, max_w);
        let frame = self.frame_idx;
        if let Some(entry) = self.shape_cache.get_mut(&key) {
            entry.last_used_frame = frame;
            return key;
        }

        let line_height = (spec.size * 1.36).ceil().max(spec.size + 3.0);
        let metrics = Metrics::new(spec.size, line_height);
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        let attrs = Self::build_attrs(&self.primary_family, spec);
        {
            let mut b = buf.borrow_with(&mut self.font_system);
            b.set_wrap(if max_w.is_some() {
                Wrap::WordOrGlyph
            } else {
                Wrap::None
            });
            b.set_size(max_w, None);
            b.set_text(text, &attrs, Shaping::Advanced, None);
            b.shape_until_scroll(true);
        }

        let mut max_line_w = 0.0_f32;
        let mut lines = 0usize;
        for run in buf.layout_runs() {
            max_line_w = max_line_w.max(run.line_w);
            lines += 1;
        }
        let total_h = (lines.max(1) as f32) * line_height;
        self.shape_cache.insert(
            key,
            CachedBuffer {
                last_used_frame: frame,
                buffer: buf,
                width: max_line_w,
                height: total_h,
            },
        );
        key
    }

    pub fn measure(&mut self, text: &str, spec: FontSpec, max_w: Option<f32>) -> Vec2 {
        if text.is_empty() {
            return vec2(0.0, (spec.size * 1.36).ceil().max(spec.size + 3.0));
        }
        let key = self.get_or_shape(text, spec, max_w);
        let entry = &self.shape_cache[&key];
        vec2(entry.width, entry.height)
    }

    pub fn layout_glyphs(
        &mut self,
        text: &str,
        anchor: Pos2,
        align: Align2,
        spec: FontSpec,
        max_w: Option<f32>,
        scale: f32,
    ) -> (Vec2, Vec<(CacheKey, i32, i32)>) {
        if text.is_empty() {
            return (Vec2::ZERO, Vec::new());
        }
        let key = self.get_or_shape(text, spec, max_w);
        let entry = &self.shape_cache[&key];
        let size = vec2(entry.width, entry.height);

        let top_left = match align {
            Align2::LEFT_TOP => anchor,
            Align2::CENTER_TOP => pos2(anchor.x - size.x * 0.5, anchor.y),
            Align2::RIGHT_TOP => pos2(anchor.x - size.x, anchor.y),
            Align2::LEFT_CENTER => pos2(anchor.x, anchor.y - size.y * 0.5),
            Align2::CENTER_CENTER => pos2(anchor.x - size.x * 0.5, anchor.y - size.y * 0.5),
            Align2::RIGHT_CENTER => pos2(anchor.x - size.x, anchor.y - size.y * 0.5),
        };
        let origin_px = ((top_left.x * scale).round(), (top_left.y * scale).round());
        let mut out = Vec::new();
        for run in entry.buffer.layout_runs() {
            let run_y_px = (run.line_y * scale).round() as i32;
            for glyph in run.glyphs.iter() {
                let phys = glyph.physical(origin_px, scale);
                out.push((phys.cache_key, phys.x, phys.y + run_y_px));
            }
        }
        (size, out)
    }

    pub fn rasterize(
        &mut self,
        cache_key: CacheKey,
    ) -> Option<(i32, i32, u32, u32, bool, Vec<u8>)> {
        let image = self
            .swash_cache
            .get_image(&mut self.font_system, cache_key)
            .as_ref()?;
        let left = image.placement.left;
        let top = image.placement.top;
        let w = image.placement.width;
        let h = image.placement.height;
        let is_color = matches!(image.content, SwashContent::Color);
        Some((left, top, w, h, is_color, image.data.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inter_variable_shapes_tabular_and_heading_weights_cleanly() {
        let mut engine = TextEngine::new();
        let a = engine.measure("1.20", FontSpec::tabular(12.5), None);
        let b = engine.measure("8.88", FontSpec::tabular(12.5), None);
        assert!(
            (a.x - b.x).abs() < 0.01,
            "tabular figures mismatch: {a:?} vs {b:?}"
        );
        let hero = engine.measure("AJAZZ AK820 Max", FontSpec::hero(22.0), None);
        assert!(hero.x > 80.0 && hero.y >= 24.0);
    }
}
