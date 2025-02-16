use std::{cell::RefCell, rc::Rc};

use macroquad::{
    input::{is_key_down, is_key_pressed, KeyCode},
    math::Vec2,
    window::{screen_height, screen_width},
};

use crate::{
    game::cannon::{
        ANGLE_STEP, MAX_FORCE, MAX_ROTATION, MIN_FORCE, MIN_ROTATION, SHOOT_FORCE_STEP,
    },
    neural_network::neural_network_f::NeuralNetwork,
};

/// Agora as ações são contínuas (Angle, Force) e Shoot é booleana.
#[derive(Debug)]
pub enum CannonAction {
    Angle(f32), // define um novo ângulo (ou variação) do canhão
    Force(f32), // define uma nova força (ou variação) do canhão
    Shoot,
}

/// Trait de controlador
pub trait Controller {
    fn get_output(&mut self, angle: f32, shoot_force: f32, dist_alvo: Vec2) -> Vec<CannonAction>;
}

/// --- Implementação da Rede Neural ---
impl Controller for Rc<RefCell<NeuralNetwork>> {
    fn get_output(
        &mut self,
        angle_atual: f32,
        shoot_force_atual: f32,
        dist_alvo: Vec2,
    ) -> Vec<CannonAction> {
        // Distância até o alvo (você pode normalizar dx e dy também, se quiser).
        let dx = (dist_alvo.x / screen_width()) as f64;
        let dy = (dist_alvo.y / screen_height()) as f64;
        let normalized_angle = (angle_atual - MIN_ROTATION) / (MAX_ROTATION - MIN_ROTATION);
        let normalized_force = (shoot_force_atual - MIN_FORCE) / (MAX_FORCE - MIN_FORCE);
        // Monta input para a rede
        let input = vec![
            dx, // dist em X
            dy, // dist em Y
            //normalized_angle as f64, // ângulo normalizado
            normalized_force as f64, // força normalizada
        ];

        // Roda a rede
        let mut nn = self.borrow_mut();
        nn.feed(&input);
        let output = nn.get_output().unwrap();
        // Aqui esperamos 3 saídas: [angle_out, force_out, shoot_out]
        // Cada saída, se tanh, já estará em [-1..1].

        // Clampa para [-1..1] (por garantia)
        let angle_out = output[0].clamp(-1.0, 1.0);

        let mut actions = Vec::new();

        // Exemplo: interpretamos angle_out como “delta” multiplicado por (ANGLE_STEP * 5.0)
        let novo_angle = angle_out as f32 * MAX_ROTATION;
        actions.push(CannonAction::Angle(novo_angle));

        //let nova_force = force_out as f32 * (MAX_FORCE - MIN_FORCE) + MIN_FORCE;
        //actions.push(CannonAction::Force(shoot_force_atual));

        // Se shoot_out > 0.0 => atira (você pode usar outro limiar, ex. > 0.5)
        // if shoot_out > 0.0 {
        //     actions.push(CannonAction::Shoot);
        // }

        actions
    }
}

/// --- Implementação de um Controlador Humano, se quiser ---
pub struct HumanController {
    angle: f32,
    force: f32,
}

impl HumanController {
    pub fn new() -> Self {
        HumanController {
            angle: 0.0,
            force: 0.0,
        }
    }
}

impl Controller for HumanController {
    fn get_output(&mut self, _: f32, _: f32, _: Vec2) -> Vec<CannonAction> {
        let mut actions = Vec::new();

        if is_key_down(KeyCode::Right) {
            self.angle += ANGLE_STEP;
            actions.push(CannonAction::Angle(self.angle));
        }
        if is_key_down(KeyCode::Left) {
            self.angle -= ANGLE_STEP;
            actions.push(CannonAction::Angle(self.angle));
        }
        if is_key_down(KeyCode::Up) {
            self.force += SHOOT_FORCE_STEP;
            actions.push(CannonAction::Force(self.force));
        }
        if is_key_down(KeyCode::Down) {
            self.force -= SHOOT_FORCE_STEP;
            actions.push(CannonAction::Force(self.force));
        }
        if is_key_pressed(KeyCode::Space) {
            actions.push(CannonAction::Shoot);
        }
        actions
    }
}
