//! Estado de um canhão durante uma geração. Sem textura nem macroquad: a física e a
//! medição vêm de crate::sim, então pode ser simulado em qualquer thread.

use crate::sim::{self, Scenario, P};

pub use crate::sim::{HIT_RADIUS, MAX_FORCE, MAX_ROTATION, MIN_FORCE, MIN_ROTATION};

pub const SHOOT_FORCE_STEP: f32 = 30.0;
pub const ANGLE_STEP: f32 = 0.05;

pub struct Cannon {
    pub angle: f32,       // radianos, 0 = para cima
    pub shoot_force: f32, // velocidade inicial
    pub ammo: i32,
    pub trajectory: Vec<P>,
    pub blocked: bool, // a trajetória atual bateu num obstáculo

    // Estatísticas da geração
    pub error_sum: f64,
    pub frames: u32,
    pub hits: u32,
    pub last_error: f32,
}

impl Cannon {
    pub fn new() -> Self {
        Self {
            angle: 0.6,
            shoot_force: (MIN_FORCE + MAX_FORCE) / 2.0,
            ammo: 3,
            trajectory: Vec::with_capacity(256),
            blocked: false,
            error_sum: 0.0,
            frames: 0,
            hits: 0,
            last_error: f32::MAX,
        }
    }

    pub fn consume_ammo(&mut self) {
        if self.ammo > 0 {
            self.ammo -= 1;
        }
    }

    /// Simula o tiro atual no cenário e acumula o erro até `target`.
    pub fn shoot_and_record(&mut self, sc: &Scenario, target: P) {
        self.blocked = sim::trajectory(self.angle, self.shoot_force, &sc.obstacles, &mut self.trajectory);
        let d = sim::min_distance(&self.trajectory, target);
        self.error_sum += d.min(sim::ERROR_CLIP) as f64;
        self.frames += 1;
        if d <= HIT_RADIUS {
            self.hits += 1;
        }
        self.last_error = d;
    }

    /// Erro médio (px) da geração; menor é melhor.
    pub fn mean_error(&self) -> f64 {
        if self.frames == 0 {
            sim::ERROR_CLIP as f64
        } else {
            self.error_sum / self.frames as f64
        }
    }

    pub fn hit_rate(&self) -> f64 {
        if self.frames == 0 {
            0.0
        } else {
            self.hits as f64 / self.frames as f64
        }
    }
}
