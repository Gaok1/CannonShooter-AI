use std::sync::RwLock;

use ::rand::{prelude::*, random_range};
use macroquad::prelude::*;

use super::{
    cannon::{Cannon, DEFAULT_SHOOT_FORCE, MAX_FORCE, MIN_FORCE},
    cannon_ball::{CannonBall, TIME_STEP},
    cenario::Cenario,
};
use crate::{
    traits::controler::{CannonAction, Controller},
    DRAWING,
};
const TargetSpriteSize: f32 = 32.0;
const TargetSpriteHeight: f32 = 32.0;

const error_limit_step: f32 = 2.0;
const error_limite_cap: f32 = 25.0;

pub static ERROR_LIMIT: RwLock<f32> = RwLock::new(34.0);
static SHOOT_FORCE: RwLock<f32> = RwLock::new(0.0);

const LIFES: i32 = 5;

// player does not need to control force anymore

/// Estrutura que une o controlador e o canhão
pub struct Player {
    pub controller: Box<dyn Controller>,
    pub cannon: Cannon,
    pub alive: bool,
    pub lifes: i32,
}

pub struct CannonShooter {
    pub cenario: Cenario,
    pub target_sprite: Texture2D,
    pub target_position: Vec2, // Posição do alvo em pixels
    cannon_ball_texture: Texture2D,
    pub players: Vec<Player>,
}

impl CannonShooter {
    pub async fn new(
        cenario: Cenario,
        n_players: usize,
        controllers: Vec<Box<dyn Controller>>,
    ) -> Self {
        assert_eq!(n_players, controllers.len());

        let cannon_sprite = load_texture("sprite/cannon.png").await.unwrap();
        let cannon_ball_sprite = load_texture("sprite/cannonBall.png").await.unwrap();
        let target_sprite = load_texture("sprite/target.png").await.unwrap();

        // Cria players unindo canhões e controladores
        let mut players = Vec::new();
        for controller in controllers.into_iter() {
            let cannon = Cannon::new(cannon_sprite.clone(), vec2(250.0, 850.0));
            players.push(Player {
                cannon,
                controller,
                alive: true,
                lifes: LIFES,
            });
        }

        // Define um alvo aleatório
        let tx = random_range(400.0..(screen_width() - 400.0));
        let ty = random_range(200.0..(screen_height() - 200.0));
        let force = random_range(MIN_FORCE..MAX_FORCE);
        *SHOOT_FORCE.write().unwrap() = force;
        Self {
            cenario,
            target_sprite,
            cannon_ball_texture: cannon_ball_sprite,
            target_position: vec2(tx, ty),
            players,
        }
    }

    /// Reinicia o jogo: reseta munição, trajetória e pontuação de cada canhão e reposiciona o alvo
    pub async fn restart(&mut self, new_controllers: Vec<Box<dyn Controller>>) {
        assert_eq!(self.players.len(), new_controllers.len());
        // Atualiza os controladores e reseta cada canhão
        let mut new_controlers = new_controllers.into_iter();
        for player in self.players.iter_mut() {
            player.controller = new_controlers.next().unwrap();
            player.cannon.angle = 0.0;
            player.cannon.shoot_force = DEFAULT_SHOOT_FORCE;
            player.cannon.ammo = 3;
            player.cannon.position_px = vec2(250.0, 850.0);
            player.cannon.trajectory.clear();
            player.cannon.score = 0.0;
            player.cannon.update_positions();
            player.alive = true;
            player.lifes = LIFES;
        }

        let tx = random_range(400.0..(screen_width() - 400.0));
        let ty = random_range(200.0..(screen_height() - 200.0));
        let force = random_range(MIN_FORCE..MAX_FORCE);
        *SHOOT_FORCE.write().unwrap() = force;
        self.target_position = vec2(tx, ty);
    }


    pub fn draw_header(&self) {
        draw_text(
            &format!("Shoot Force: {:.2}", *SHOOT_FORCE.read().unwrap()),
            400.0,
            100.0,
            40.0,
            BLACK,
        );
    }

    /// Processa o fim da rodada: para cada player, calcula a pontuação com base no MSE da trajetória,
    /// reseta a munição e limpa a trajetória; reposiciona o alvo.
    pub fn reset_round(&mut self) {
        println!("Reset round");
        let error_limit = *ERROR_LIMIT.read().unwrap();
        for player in self.players.iter_mut() {
            player.cannon.calculate_score(self.target_position,error_limit); // Avalia usando MSE
            player.cannon.ammo = 3; // Reseta a munição
            player.cannon.trajectory.clear(); // Limpa a trajetória
            player.lifes = LIFES;
            player.alive = true;
        }

        let tx = random_range(400.0..(screen_width() - 400.0));
        let ty = random_range(200.0..(screen_height() - 200.0));
        let force = random_range(MIN_FORCE..MAX_FORCE);
        *SHOOT_FORCE.write().unwrap() = force;
        self.target_position = vec2(tx, ty);
    }

    /// Lê as ações dos controladores e aplica-as aos canhões dos players
    pub fn handle_input(&mut self) {
        let shoot_force = *SHOOT_FORCE.read().unwrap();
        for player in self.players.iter_mut() {
            let dx = self.target_position.x - player.cannon.position_px.x;
            let dy = self.target_position.y - player.cannon.position_px.y;
            let dist_to_target = vec2(dx, dy);
            player.cannon.shoot_force = shoot_force;
            let actions =
                player
                    .controller
                    .get_output(player.cannon.angle, shoot_force, dist_to_target);

            for action in actions {
                match action {
                    CannonAction::Angle(new_angle) => {
                        player.cannon.angle = new_angle
                            .clamp(super::cannon::MIN_ROTATION, super::cannon::MAX_ROTATION);
                    }
                    CannonAction::Force(new_force) => {
                        player.cannon.shoot_force =
                            new_force.clamp(super::cannon::MIN_FORCE, super::cannon::MAX_FORCE);
                    }
                    CannonAction::Shoot => {
                        if player.cannon.can_shoot() {
                            player.cannon.consume_ammo();
                            player.cannon.update_positions();
                            // Aqui você pode criar uma bala, se necessário
                        }
                    }
                }
            }
        }
    }

    /// Atualiza os players: atualiza posições, simula a trajetória e avalia (via MSE) a pontuação a cada frame.
    pub fn update(&mut self) {
        let error_limit = *ERROR_LIMIT.read().unwrap();
        for player in self.players.iter_mut() {
            if player.alive == false {
                continue;
            }
            player.cannon.update_positions();
            player.cannon.calculate_trajectory();
            // Avalia a cada frame e atualiza a pontuação do canhão
            let error = player.cannon.calculate_score(self.target_position,error_limit);
            if error > *ERROR_LIMIT.read().unwrap() {
                player.lifes -= 1;
                if player.lifes == 0 {
                    
                }
            }
        }
        self.move_target();
    }

    pub fn decrease_error_limit(&mut self) {
        let mut error_limit = ERROR_LIMIT.write().unwrap();
        *error_limit -= error_limit_step;
        *error_limit = (*error_limit).max(error_limite_cap);
        println!("Error limit: {}", *error_limit);
    }

    /// Move o alvo para uma posição aleatória, mantendo-o dentro dos limites da tela.
    pub fn move_target(&mut self) {
        let direction = random_range(0..4);
        let step = 10.0;
        match direction {
            0 => self.target_position.x += step,
            1 => self.target_position.x -= step,
            2 => self.target_position.y += step,
            _ => self.target_position.y -= step,
        }
        if self.target_position.x < 0.0 {
            self.target_position.x = 0.0;
        }
        if self.target_position.x > screen_width() {
            self.target_position.x = screen_width();
        }
        if self.target_position.y < 0.0 {
            self.target_position.y = 0.0;
        }
        if self.target_position.y > 900.0 {
            self.target_position.y = 850.0;
        }
    }

    /// Desenha o cenário, o alvo e os players (com as trajetórias dos canhões)
    pub fn draw(&self) {
        self.cenario.draw();

        // Desenha os players, limitando a quantidade desenhada (parâmetro DRAWING)
        for (i, player) in self.players.iter().enumerate() {
            if i < DRAWING {
                player.cannon.draw();
                player.cannon.draw_trajectory();
            }
        }
        // Desenha o alvo

        draw_texture_ex(
            &self.target_sprite,
            self.target_position.x - 16.0,
            self.target_position.y - 16.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(TargetSpriteSize, TargetSpriteHeight)),
                ..Default::default()
            },
        );
        let error_limit = *ERROR_LIMIT.read().unwrap();
        draw_circle_lines(
            self.target_position.x,
            self.target_position.y,
            error_limit,
            2.0,
            RED,
        );
        self.draw_header();
    }

    /// Ordena os players pela pontuação de forma decrescente.
    pub fn sort_by_score(&mut self) {
        self.players
            .sort_by(|a, b| b.cannon.score.partial_cmp(&a.cannon.score).unwrap());
    }

    /// Retorna as pontuações individuais dos players.
    pub fn get_scores(&self) -> Vec<f64> {
            self.players.iter().map(|p| p.cannon.score ).collect()
    }

    /// Retorna o índice do player com melhor pontuação (maior score).
    pub fn best_index(&mut self) -> usize {
        self.sort_by_score();
        self.players.iter().position(|p| p.cannon.score == self.players[0].cannon.score).unwrap()
    }
}
