use macroquad::prelude::*;

pub const GRAVITY: f32 = 200.0;
pub const TIME_STEP: f32 = 0.016; // avanço de tempo fixo (~60 steps/seg)

pub struct CannonBall {
    // Posição atual (computada a cada passo)
    pub position: Vec2,
    // Ativa ou não
    pub is_active: bool,

    // Sprite, etc.
    pub sprite: Texture2D,
    pub sprite_size: Vec2,

    // Parâmetros iniciais para a fórmula balística
    pub init_pos: Vec2,
    pub init_vel: Vec2,

    // Tempo acumulado na simulação
    pub time: f32,

    // Distância mínima ao alvo, usada p/ score
    pub min_dist_to_target: f32,
}

impl CannonBall {
    pub fn new(sprite: Texture2D, init_pos: Vec2, init_vel: Vec2) -> Self {
        Self {
            position: init_pos,
            is_active: true,
            sprite,
            sprite_size: vec2(40.0, 30.0),

            init_pos,
            init_vel,
            time: 0.0,

            min_dist_to_target: f32::MAX,
        }
    }

    pub fn update(&mut self, target: Vec2) {
        if !self.is_active {
            return;
        }

        // Avança tempo fixo
        self.time += TIME_STEP;

        let t = self.time;
        // vx0, vy0
        let vx0 = self.init_vel.x;
        let vy0 = self.init_vel.y;

        // balística
        let x = self.init_pos.x + vx0 * t;
        let y = self.init_pos.y + vy0 * t + 0.5 * GRAVITY * t * t;

        self.position = vec2(x, y);

        // Atualiza min_dist_to_target
        let dx = x - target.x;
        let dy = y - target.y;
        let dist = (dx*dx + dy*dy).sqrt();
        if dist < self.min_dist_to_target {
            self.min_dist_to_target = dist;
        }

        // Se cair fora da tela, desativa
        if self.position.y > screen_height() {
            self.is_active = false;
        }
    }

    /// Desenha a bala
    pub fn draw(&self) {
        if !self.is_active {
            return;
        }
        draw_texture_ex(
            &self.sprite,
            self.position.x,
            self.position.y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(self.sprite_size),
                ..Default::default()
            },
        );
    }
}

impl Clone for CannonBall {
    fn clone(&self) -> Self {
        Self {
            position: self.position,
            is_active: self.is_active,
            sprite: self.sprite.clone(),
            sprite_size: self.sprite_size,
            init_pos: self.init_pos,
            init_vel: self.init_vel,
            time: self.time,
            min_dist_to_target: self.min_dist_to_target,
        }
    }
}