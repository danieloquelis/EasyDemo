//! Critically-damped-ish spring integrators used for camera and cursor motion.

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub pos: f64,
    pub vel: f64,
    pub stiffness: f64,
    /// 1.0 = critically damped.
    pub damping_ratio: f64,
}

impl Spring {
    pub fn new(pos: f64, stiffness: f64, damping_ratio: f64) -> Self {
        Self { pos, vel: 0.0, stiffness, damping_ratio }
    }

    /// Semi-implicit Euler with substeps for stability.
    pub fn step(&mut self, target: f64, dt: f64) {
        let sub = 4;
        let h = dt / sub as f64;
        let c = 2.0 * self.damping_ratio * self.stiffness.sqrt();
        for _ in 0..sub {
            let acc = self.stiffness * (target - self.pos) - c * self.vel;
            self.vel += acc * h;
            self.pos += self.vel * h;
        }
    }

    pub fn snap(&mut self, target: f64) {
        self.pos = target;
        self.vel = 0.0;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spring2 {
    pub x: Spring,
    pub y: Spring,
}

impl Spring2 {
    pub fn new(x: f64, y: f64, stiffness: f64, damping_ratio: f64) -> Self {
        Self { x: Spring::new(x, stiffness, damping_ratio), y: Spring::new(y, stiffness, damping_ratio) }
    }
    pub fn step(&mut self, tx: f64, ty: f64, dt: f64) {
        self.x.step(tx, dt);
        self.y.step(ty, dt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converges_without_overshoot() {
        let mut s = Spring::new(0.0, 100.0, 1.0);
        let mut max: f64 = 0.0;
        for _ in 0..600 {
            s.step(1.0, 1.0 / 120.0);
            max = max.max(s.pos);
        }
        assert!((s.pos - 1.0).abs() < 1e-3);
        assert!(max < 1.0 + 1e-3);
    }
}
