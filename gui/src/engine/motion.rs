use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(u64);

impl Id {
    pub fn new(label: impl Hash) -> Self {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        label.hash(&mut h);
        Self(h.finish())
    }

    pub fn with(self, child: impl Hash) -> Self {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.0.hash(&mut h);
        child.hash(&mut h);
        Self(h.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringPreset {
    /// Critically damped (`zeta = 1.0`, `w = 24 rad/s`): zero overshoot, calm layout/tab/accordion motion.
    Smooth,
    /// Subtle Apple bounce (`zeta = 0.86`, `w = 30 rad/s`): crisp capsules, switches, sliders, presets.
    Snappy,
    /// Tactile responsive rebound (`zeta = 0.72`, `w = 28 rad/s`): press squish, confirmation pop.
    Bouncy,
}

impl SpringPreset {
    #[inline]
    pub fn params(self) -> (f32, f32) {
        match self {
            Self::Smooth => (24.0, 1.0),
            Self::Snappy => (30.0, 0.86),
            Self::Bouncy => (28.0, 0.72),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub target: f32,
}

impl Spring {
    pub fn settled(x: f32) -> Self {
        Self {
            x,
            v: 0.0,
            target: x,
        }
    }

    /// Closed-form damped harmonic spring step invariant across 30/60/90/120/240 Hz.
    /// Returns `true` while still settling, `false` once snapped cleanly to target.
    pub fn step(&mut self, target: f32, preset: SpringPreset, dt: f32) -> bool {
        self.target = target;
        let (w, zeta) = preset.params();
        let dt = dt.clamp(0.0, 0.064);
        let offset = self.x - target;

        if zeta >= 0.999 {
            let c = self.v + w * offset;
            let decay = (-w * dt).exp();
            self.x = target + (offset + c * dt) * decay;
            self.v = (self.v - w * c * dt) * decay;
        } else {
            let wd = w * (1.0 - zeta * zeta).max(1e-4).sqrt();
            let decay = (-zeta * w * dt).exp();
            let a = offset;
            let b = (self.v + zeta * w * offset) / wd;
            let (sin_t, cos_t) = (wd * dt).sin_cos();
            self.x = target + decay * (a * cos_t + b * sin_t);
            self.v = decay * ((b * wd - zeta * w * a) * cos_t - (a * wd + zeta * w * b) * sin_t);
        }

        if (self.x - target).abs() < 0.0015 && self.v.abs() < 0.015 {
            self.x = target;
            self.v = 0.0;
            false
        } else {
            true
        }
    }
}

pub struct MotionEngine {
    springs: HashMap<Id, Spring>,
    pub reduce_motion: bool,
    pub any_active: bool,
    dt: f32,
}

impl Default for MotionEngine {
    fn default() -> Self {
        Self {
            springs: HashMap::new(),
            reduce_motion: false,
            any_active: false,
            dt: 1.0 / 60.0,
        }
    }
}

impl MotionEngine {
    pub fn begin_frame(&mut self, dt: f32, reduce_motion: bool) {
        self.dt = dt.clamp(0.001, 0.05);
        self.reduce_motion = reduce_motion;
        self.any_active = false;
    }

    pub fn value(&mut self, id: Id, target: f32, preset: SpringPreset) -> (f32, f32) {
        if self.reduce_motion {
            let s = Spring::settled(target);
            self.springs.insert(id, s);
            return (target, 0.0);
        }
        let s = self
            .springs
            .entry(id)
            .or_insert_with(|| Spring::settled(target));
        if ((s.x - target).abs() >= 0.0015
            || s.v.abs() >= 0.015
            || (s.target - target).abs() > 1e-5)
            && s.step(target, preset, self.dt)
        {
            self.any_active = true;
        }
        (s.x, s.v)
    }

    #[inline]
    pub fn smooth(&mut self, id: Id, target: f32) -> f32 {
        self.value(id, target, SpringPreset::Smooth).0
    }

    #[inline]
    pub fn snappy(&mut self, id: Id, target: f32) -> f32 {
        self.value(id, target, SpringPreset::Snappy).0
    }

    #[inline]
    pub fn bouncy(&mut self, id: Id, target: f32) -> f32 {
        self.value(id, target, SpringPreset::Bouncy).0
    }

    /// Snappy spring + instantaneous velocity for volume-preserving droplet elongation.
    #[inline]
    pub fn droplet(&mut self, id: Id, target: f32) -> (f32, f32) {
        self.value(id, target, SpringPreset::Snappy)
    }

    /// Reset a running spring immediately (e.g. direct drag tracking).
    pub fn snap(&mut self, id: Id, x: f32) {
        self.springs.insert(id, Spring::settled(x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_preserves_velocity_on_midflight_reversal_and_settles() {
        let mut s = Spring::settled(0.0);
        assert!(s.step(1.0, SpringPreset::Snappy, 0.03));
        let mid = s.x;
        assert!(s.v > 0.0);
        // Reversing target should carry momentum forward briefly before turning around.
        s.step(0.0, SpringPreset::Snappy, 0.002);
        assert!(s.x > mid);
        for _ in 0..90 {
            s.step(0.0, SpringPreset::Snappy, 1.0 / 60.0);
        }
        assert!(s.x.abs() < 0.002);
        assert_eq!(s.v, 0.0);
    }

    #[test]
    fn reduce_motion_snaps_immediately() {
        let mut m = MotionEngine::default();
        m.begin_frame(0.016, false);
        assert_eq!(m.snappy(Id::new("a"), 0.0), 0.0);
        let step1 = m.snappy(Id::new("a"), 1.0);
        assert!(step1 > 0.0 && step1 < 1.0);

        m.begin_frame(0.016, true);
        assert_eq!(m.snappy(Id::new("a"), 0.0), 0.0);
        assert!(!m.any_active);
    }
}
