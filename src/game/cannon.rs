use macroquad::prelude::*;

use super::cannon_shooter;

// Limites de rotação
pub const MIN_ROTATION: f32 = -1.5;
pub const MAX_ROTATION: f32 = 1.5;

// Faixa de força do tiro
pub const MIN_FORCE: f32 = 700.0;
pub const MAX_FORCE: f32 = 900.0;
pub const DEFAULT_SHOOT_FORCE: f32 = 400.0;
pub const SHOOT_FORCE_STEP: f32 = 30.0;
pub const ANGLE_STEP: f32 = 0.05;

// Tamanho do sprite e offsets
pub const CANNON_WIDTH: f32 = 120.0;
pub const CANNON_HEIGHT: f32 = 140.0;

pub const PIVOT_OFFSET_P: Vec2 = Vec2::new(62.0, 130.0);
pub const SHOT_LOCAL_OFFSET_P: Vec2 = Vec2::new(0.0, -65.0);

/// Estrutura do canhão: guarda ângulo, força, munição, posição, trajetória e pontuação.
/// A avaliação (score) é feita a cada frame usando o erro médio quadrático (MSE) entre
/// os pontos da trajetória simulada e a posição do alvo.
pub struct Cannon {
    pub sprite: Texture2D, // Sprite do canhão
    pub position_px: Vec2, // Posição (canto superior esquerdo) em pixels
    pub ammo: i32,         // Munição disponível
    pub angle: f32,        // Ângulo atual (em radianos)
    pub shoot_force: f32,  // Força do tiro

    // Campos calculados a cada frame para desenho
    pub pivot_pixels: Vec2,
    pub shot_position_pixels: Vec2,

    // Vetor de pontos da trajetória da bala (para avaliação)
    pub trajectory: Vec<Vec2>,

    // Pontuação acumulada do canhão (quanto maior, melhor)
    pub score: f64,
}

impl Cannon {
    pub fn new(sprite: Texture2D, position_px: Vec2) -> Self {
        Self {
            sprite,
            position_px,
            ammo: 3,
            angle: 0.0,
            shoot_force: DEFAULT_SHOOT_FORCE,
            pivot_pixels: Vec2::ZERO,
            shot_position_pixels: Vec2::ZERO,
            trajectory: Vec::new(),
            score: 0.0,
        }
    }

    pub fn increase_angle(&mut self) {
        self.angle = (self.angle + ANGLE_STEP).min(MAX_ROTATION);
    }

    pub fn decrease_angle(&mut self) {
        self.angle = (self.angle - ANGLE_STEP).max(MIN_ROTATION);
    }

    pub fn increase_force(&mut self) {
        self.shoot_force = (self.shoot_force + SHOOT_FORCE_STEP).min(MAX_FORCE);
    }

    pub fn decrease_force(&mut self) {
        self.shoot_force = (self.shoot_force - SHOOT_FORCE_STEP).max(MIN_FORCE);
    }

    /// Retorna true se o canhão puder atirar.
    pub fn can_shoot(&self) -> bool {
        self.ammo > 0
    }

    /// Consome 1 de munição, se houver disponível.
    pub fn consume_ammo(&mut self) {
        if self.ammo > 0 {
            self.ammo -= 1;
        }
    }

    /// Atualiza as posições do pivô e do ponto do tiro aplicando a rotação.
    pub fn update_positions(&mut self) {
        // Calcula o pivô: posição do canhão + offset
        self.pivot_pixels = self.position_px + PIVOT_OFFSET_P;

        // Calcula a posição do tiro sem rotação (bocal)
        let bocal_sem_rot = self.pivot_pixels + SHOT_LOCAL_OFFSET_P;
        let dx = bocal_sem_rot.x - self.pivot_pixels.x;
        let dy = bocal_sem_rot.y - self.pivot_pixels.y;

        // Aplica a rotação ao vetor de offset
        let cos_r = self.angle.cos();
        let sin_r = self.angle.sin();
        let x_rot = dx * cos_r - dy * sin_r;
        let y_rot = dx * sin_r + dy * cos_r;

        self.shot_position_pixels = self.pivot_pixels + vec2(x_rot, y_rot);
    }

    /// Desenha o canhão na tela.
    pub fn draw(&self) {
        draw_texture_ex(
            &self.sprite,
            self.position_px.x,
            self.position_px.y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(Vec2::new(CANNON_WIDTH, CANNON_HEIGHT)),
                rotation: self.angle,
                pivot: Some(self.pivot_pixels),
                ..Default::default()
            },
        );
    }

    /// Simula a trajetória do tiro e armazena os pontos em `trajectory`.
    /// Usa a equação do movimento:
    /// x = x0 + vx * t  
    /// y = y0 + vy * t + 0.5 * GRAVITY * t²  
    pub fn calculate_trajectory(&mut self) {
        self.trajectory.clear();

        let x0 = self.shot_position_pixels.x;
        let y0 = self.shot_position_pixels.y;

        let vx0 = self.shoot_force * self.angle.sin();
        let vy0 = -self.shoot_force * self.angle.cos();

        let step = 0.066;
        let max_steps = 200;
        let mut t = 0.0;

        for _ in 0..max_steps {
            t += step;
            let x = x0 + vx0 * t;
            let y = y0 + vy0 * t + 0.5 * super::cannon_ball::GRAVITY * t * t;
            if y > screen_height() {
                break;
            }
            self.trajectory.push(vec2(x, y));
        }
    }

    /// Desenha a trajetória do tiro conectando os pontos armazenados.
    pub fn draw_trajectory(&self) {
        if self.trajectory.is_empty() {
            return;
        }
        let mut prev_point = self.shot_position_pixels;
        for point in &self.trajectory {
            draw_line(prev_point.x, prev_point.y, point.x, point.y, 2.0, BLUE);
            prev_point = *point;
        }
    }

    /// Constante para reduzir a pontuação
    const SCORE_SCALE: f64 = 100.0;

    /// Retorna o erro (distância²) do ponto da trajetória que mais se aproxima do alvo.
    pub fn evaluate_min_error(&self, target_position: Vec2) -> f32 {
        if self.trajectory.is_empty() {
            return f32::MAX;
        }
        let mut min_distance = f32::MAX;
        // Calcula a distância do alvo para cada ponto da trajetória
        // e retorna a menor distância encontrada
        for point in &self.trajectory {
            let dx = target_position.x - point.x;
            let dy = target_position.y - point.y;
            let distance = f32::sqrt(dx * dx + dy * dy);
            if distance < min_distance {
                min_distance = distance;
            }
        }
        min_distance
    }

    pub fn calculate_score(&mut self, target_position: Vec2, error_limit: f32) -> f32 {
        let min_distance = self.evaluate_min_error(target_position);
        let max_distance =
            f32::sqrt(screen_width() * screen_width() + screen_height() * screen_height());
        let partial_score = (max_distance - min_distance).max(0.0) as f64;
        // Converte para inteiro e acumula a pontuação
        if min_distance > error_limit {
            let mut penalty = (min_distance - error_limit) * 10.0;
            penalty *= penalty;
            self.score -= penalty as f64;
        }

        self.score += partial_score / Self::SCORE_SCALE;
        min_distance
    }
}
