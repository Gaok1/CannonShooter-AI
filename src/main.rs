use std::cell::RefCell;
use std::rc::Rc;

use macroquad::prelude::*;

// Módulos do seu jogo e da rede neural
mod game;
mod neural_network;
mod traits;

// Imports que precisamos
use ::rand::seq::IndexedRandom;
use ::rand::{random, random_range, thread_rng, Rng};
use game::cannon_shooter::CannonShooter;
use game::cenario::Cenario;
use neural_network::network_drawer::NetworkDrawer;
use neural_network::neural_network_f::{NeuralNetwork, NeuralNetworkModel};
use neural_network::neuron::ActivationFunction as AF;
use traits::controler::{CannonAction, Controller};

// Parâmetros do treinamento
const PLAYERS: usize = 1200; // número de canhões (redes) em cada geração
const GENERATIONS: usize = 600; // quantas gerações iremos rodar
const FRAMES_PER_GEN: usize = 100; // quantos frames cada geração “joga”
const ELITE_FRACTION: f64 = 0.06;
const MUTATION_RATE: f64 = 0.999;
pub const DRAWING: usize = 100;
pub const ROUNDS: usize = 3;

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
    let neural_network_model =
        NeuralNetworkModel::new(3, vec![8,5, 1], 
            vec![AF::Relu ,AF::Relu, AF::Tanh]);

    let mut generation_media: Vec<f32> = vec![];

    // Cria N redes neurais random
    let nets: Vec<NeuralNetwork> = NeuralNetwork::many_from_model(&neural_network_model, PLAYERS);

    //
    let mut brains: Vec<Rc<RefCell<NeuralNetwork>>> = nets
        .into_iter()
        .map(|nn| Rc::new(RefCell::new(nn)))
        .collect();

    let mut drawer = NetworkDrawer::new(vec2(100.0, 50.0), 15.0, 50.0, 30.0, RED);

    // 4) Cria controllers e o CannonShooter
    let controllers = make_controllers_from(&brains);
    let mut game = CannonShooter::new(Cenario::new().await, PLAYERS, controllers).await;

    // 5) Loop de gerações
    for gen in 0..GENERATIONS {
        println!("=== Geração {} ===", gen);

        // 5.1) Roda a geração por X frames
        run_generation(
            &mut game,
            FRAMES_PER_GEN,
            &brains,
            drawer.clone(),
            &generation_media,
        )
        .await;

        // 5.2) Coletar scores de cada canhão
        let scores = game.get_scores();
        let best_idx = game.best_index();

        let best_score = scores[best_idx];
        let avg_score: f64 = scores
            .iter()
            .map(|&s| s / ROUNDS as f64 )
            .sum::<f64>()
            / scores.len() as f64;

        generation_media.push(best_score as f32);
        println!("Melhor score = {}, média = {:.2}", best_score, avg_score);
        println!("Pior score = {}", scores.iter().min_by(|a, b| a.partial_cmp(b).unwrap()).unwrap());

        brains[best_idx]
            .borrow()
            .save_neural_network_bin("best_nn.bin")
            .unwrap();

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
    best_score: &Vec<f32>,
) {
    game.decrease_error_limit();
    for _ in 0..ROUNDS {
        for _ in 0..frames {
            clear_background(WHITE);
            game.handle_input();
            game.update();
            game.sort_by_score();
            game.draw();
            let best = game.best_index();
            drawer.draw(&mut brains[best].borrow_mut(), &["Angle"]);
            draw_graph(best_score, vec2(1200.0, 50.0), 500.0, 300.0, RED);
            next_frame().await;
        }
        game.reset_round();
    }
}



// Função que gera um número com distribuição normal padrão (média 0, desvio padrão 1) usando o método Box–Muller
fn sample_standard_normal<R: Rng>(rng: &mut R) -> f64 {
    let u1: f64 = rng.gen_range(0.0..1.0);
    let u2: f64 = rng.gen_range(0.0..1.0);
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

/// Evolui redes usando um GA simples (elite e mutação).
fn evolve_networks(
    old_brains: Vec<Rc<RefCell<NeuralNetwork>>>,
    scores: &[f64],
) -> Vec<Rc<RefCell<NeuralNetwork>>> {
    // 1) Índices ordenados do maior para o menor score
    let mut indices: Vec<usize> = (0..scores.len()).collect();
    indices.sort_by(|&a, &b| scores[a].partial_cmp(&scores[b]).unwrap());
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
    let mut rng = thread_rng();
    while new_brains.len() < old_brains.len() {
        let chosen_idx = *indices[..elite_count].choose(&mut rng).unwrap();
        let mut nn = old_brains[chosen_idx].borrow().clone();

        // Aplica mutação em cada peso: com chance MUTATION_RATE, soma ruído gaussiano
        let weights = nn.all_weights_mut();
        for w in weights {
            if random::<f64>() < MUTATION_RATE {
                // Substituímos random_range(-0.4, 0.4) por 0.4 * ruído ~ N(0,1)
                *w += 0.4 * sample_standard_normal(&mut rng);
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

/// Desenha um gráfico com base em um vetor de valores.
/// - `values`: vetor de valores (ex.: fitness) a serem plotados.
/// - `pos`: posição (x, y) do canto superior esquerdo do gráfico.
/// - `width`: largura total do gráfico.
/// - `height`: altura total do gráfico.
/// - `color`: cor das linhas do gráfico.
fn draw_graph(values: &[f32], pos: Vec2, width: f32, height: f32, color: Color) {
    // Se não houver valores, nada é desenhado.
    //normalize values positive only
    let min = values.iter().cloned().fold(f32::INFINITY,|a,b| a.min(b));
    let values: Vec<f32> = values.iter().map(|&x| x - min).collect();
    
    if values.is_empty() {
        return;
    }
    //header
    draw_text("Média de Pontuação", pos.x, pos.y - 20.0, 20.0, BLACK);
    // Encontra o maior valor para definir a escala do eixo y.
    let max_val = values.iter().cloned().fold(0.0, f32::max);

    // Calcula o espaçamento entre os pontos no eixo x.
    let n = values.len();
    let dx = if n > 1 {
        width / (n as f32 - 1.0)
    } else {
        width
    };

    // Calcula o fator de escala para o eixo y.
    // Se max_val for 0, usa escala 1 para evitar divisão por zero.
    let scale = if max_val > 0.0 { height / max_val } else { 1.0 };

    // Desenha as linhas conectando os pontos.
    for i in 0..n - 1 {
        let x1 = pos.x + i as f32 * dx;
        // Como o sistema de coordenadas da tela tem y crescente para baixo,
        // invertemos a posição y para que valores maiores fiquem "mais altos".
        let y1 = pos.y + height - values[i] * scale;
        let x2 = pos.x + (i + 1) as f32 * dx;
        let y2 = pos.y + height - values[i + 1] * scale;
        draw_line(x1, y1, x2, y2, 2.0, color);
    }

    // (Opcional) Desenha um contorno ao redor do gráfico.
    draw_rectangle_lines(pos.x, pos.y, width, height, 4.0, DARKGRAY);
}
