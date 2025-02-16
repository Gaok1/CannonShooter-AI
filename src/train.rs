use std::cell::RefCell;
use std::rc::Rc;

use macroquad::prelude::*;

// Módulos do seu jogo e da rede neural
mod game;
mod neural_network;
mod traits;

// Imports que precisamos
use ::rand::seq::IndexedRandom;
use ::rand::{random, thread_rng};
use game::cannon_shooter::CannonShooter;
use game::cenario::Cenario;
use neural_network::network_drawer::NetworkDrawer;
use neural_network::neural_network_f::{NeuralNetwork, NeuralNetworkModel};
use neural_network::neuron::ActivationFunction as AF;
use traits::controler::{CannonAction, Controller};

// Parâmetros do treinamento
const PLAYERS: usize = 1500; // número de canhões (redes) em cada geração
const GENERATIONS: usize = 600; // quantas gerações iremos rodar
const FRAMES_PER_GEN: usize = 50; // quantos frames cada geração “joga”
const ELITE_FRACTION: f64 = 0.12;
const MUTATION_RATE: f64 = 0.35;
pub const DRAWING: usize = 40;
pub const ROUNDS: usize = 5;

fn window_conf() -> Conf {
    Conf {
        window_title: "Cannon AI".to_string(),
        fullscreen: true,
        window_resizable: false,
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    // 1) Define o modelo da rede (ex.: 2 inputs -> camadas [7, 3] ->  ? outputs)
    let neural_network_model = NeuralNetworkModel::new(
        2,                        // 2 entradas (ex: angle, force)
        vec![7, 3],               // 2 camadas: uma oculta de 7 e a final de 3
        vec![AF::Relu, AF::Tanh], // Funções de ativação de cada camada
    );

    // 2) Cria N = PLAYERS redes neurais do zero
    let nets: Vec<NeuralNetwork> = NeuralNetwork::many_from_model(&neural_network_model, PLAYERS);

    // 3) Converte cada rede em Rc<RefCell<NeuralNetwork>>, mantendo acesso
    let mut brains: Vec<Rc<RefCell<NeuralNetwork>>> = nets
        .into_iter()
        .map(|nn| Rc::new(RefCell::new(nn)))
        .collect();

    let mut drawer = NetworkDrawer::new(
        vec2(100.0, 50.0),
        15.0,
        50.0,
        30.0,
        RED,
    );

    // 4) Cria controllers e o CannonShooter
    let controllers = make_controllers_from(&brains);
    let mut game = CannonShooter::new(Cenario::new().await, PLAYERS, controllers).await;

    // 5) Loop de gerações
    for gen in 0..GENERATIONS {
        println!("=== Geração {} ===", gen);

        // 5.1) Roda a geração por X frames
        run_generation(&mut game, FRAMES_PER_GEN, &brains, drawer.clone()).await;

        // 5.2) Coletar scores de cada canhão
        let scores = game.get_scores();
        let best_idx = scores
            .iter()
            .enumerate()
            .max_by_key(|(_i, s)| *s)
            .unwrap()
            .0;

        let best_score = scores[best_idx];
        let avg_score: f64 = scores.iter().map(|&s| s as f64).sum::<f64>() / scores.len() as f64;
        println!("Melhor score = {}, média = {:.2}", best_score, avg_score);

        brains[best_idx]
            .borrow()
            .save_neural_network_bin("best_nn.bin")
            .unwrap();

        // 5.3) (Opcional) Exibir uns frames do melhor canhão
        // show_best_canonn(game, best_idx).await; // se quiser implementar

        // 5.4) Evolui as redes
        brains = evolve_networks(brains, &scores);

        // 5.5) Constrói novos controllers e reinicia o jogo
        let new_controllers = make_controllers_from(&brains);
        game.restart(new_controllers).await;
    }

    println!("Treinamento concluído!");
}

/// Constrói `Box<dyn Controller>` para cada `Rc<RefCell<NeuralNetwork>>`
/// Assim, o CannonShooter pode usar esses controllers, mas você mantém `brains` fora.
fn make_controllers_from(brains: &Vec<Rc<RefCell<NeuralNetwork>>>) -> Vec<Box<dyn Controller>> {
    brains
        .iter()
        .map(|brain_rc| Box::new(brain_rc.clone()) as Box<dyn Controller>)
        .collect()
}

/// Roda a geração por `frames` frames.
/// (Ou você pode colocar um critério de parada, por ex. `se todos canhões sem ammo, break;`)
async fn run_generation(
    game: &mut CannonShooter,
    frames: usize,
    brains: &Vec<Rc<RefCell<NeuralNetwork>>>,
    mut drawer: NetworkDrawer,
) {
    for _ in 0..ROUNDS {
        for _ in 0..frames {
            clear_background(WHITE);

            game.draw();
            game.update();
            game.sort_by_score();
            game.handle_input();
            let best = game.best_index();
            drawer.draw(&mut brains[best].borrow_mut(), &["Angle", "Force", "Shoot"]);
            next_frame().await;
        }
        game.reset_round();
    }
}

/// Evolui redes usando um GA simples (elite e mutação).
fn evolve_networks(
    old_brains: Vec<Rc<RefCell<NeuralNetwork>>>,
    scores: &[i32],
) -> Vec<Rc<RefCell<NeuralNetwork>>> {
    // 1) Índices ordenados do maior para o menor score
    let mut indices: Vec<usize> = (0..scores.len()).collect();
    indices.sort_by_key(|&i| scores[i]);
    indices.reverse();

    let elite_count = (ELITE_FRACTION * old_brains.len() as f64).ceil() as usize;
    let elite_count = elite_count.max(1).min(old_brains.len());

    // 2) Copia as elites
    let mut new_brains = Vec::new();
    for &idx in &indices[..elite_count] {
        let cloned = deep_clone_nn(&old_brains[idx]);
        new_brains.push(cloned);
    }

    // 3) Preenche o resto mutando elites aleatórias
    while new_brains.len() < old_brains.len() {
        let chosen_idx = *indices[..elite_count].choose(&mut thread_rng()).unwrap();
        let mut nn = old_brains[chosen_idx].borrow().clone();

        // Aplica mutação
        let weights = nn.all_weights_mut();
        for w in weights {
            if random::<f64>() < MUTATION_RATE {
                *w += random::<f64>() * 0.8 - 0.4; // +/- 0.4
            }
        }
        new_brains.push(Rc::new(RefCell::new(nn)));
    }

    new_brains
}

/// Faz deep clone de um Rc<RefCell<NeuralNetwork>>
fn deep_clone_nn(original: &Rc<RefCell<NeuralNetwork>>) -> Rc<RefCell<NeuralNetwork>> {
    let borrowed = original.borrow();
    let copy_of_nn = borrowed.clone();
    Rc::new(RefCell::new(copy_of_nn))
}
