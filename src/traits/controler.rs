use macroquad::input::{is_key_down, is_key_pressed, KeyCode};

use crate::{
    eval,
    game::cannon::{ANGLE_STEP, SHOOT_FORCE_STEP},
    neural_network::neural_network_f::NeuralNetwork,
};

#[derive(Debug)]
pub enum CannonAction {
    Angle(f32), // novo ângulo absoluto (rad)
    Force(f32), // nova força absoluta
    Shoot,
}

/// Controlador de um canhão. `Send` porque a simulação roda em paralelo (rayon).
pub trait Controller: Send {
    /// `inputs` = sensores de sim::encode (alvo + obstáculos).
    fn get_output(&mut self, inputs: &[f64]) -> Vec<CannonAction>;

    /// A rede por trás do controlador, se houver (para desenhar na tela).
    fn network(&mut self) -> Option<&mut NeuralNetwork> {
        None
    }
}

/// Rede neural: entradas de sim::encode -> (ângulo, força).
impl Controller for NeuralNetwork {
    fn get_output(&mut self, inputs: &[f64]) -> Vec<CannonAction> {
        let (angle, force) = eval::policy(self, inputs);
        vec![CannonAction::Angle(angle), CannonAction::Force(force)]
    }

    fn network(&mut self) -> Option<&mut NeuralNetwork> {
        Some(self)
    }
}

/// Controlador humano (setas + espaço). Lê o teclado, então só pode ser usado
/// numa simulação na thread principal, não no passo paralelo.
#[allow(dead_code)]
pub struct HumanController {
    angle: f32,
    force: f32,
}

#[allow(dead_code)]
impl HumanController {
    pub fn new() -> Self {
        HumanController { angle: 0.0, force: 800.0 }
    }
}

impl Controller for HumanController {
    fn get_output(&mut self, _: &[f64]) -> Vec<CannonAction> {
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
