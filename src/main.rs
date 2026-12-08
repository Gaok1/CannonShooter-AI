use std::time::Instant;

use ::rand::rngs::StdRng;
use ::rand::{Rng, SeedableRng};
use macroquad::prelude::*;
use rayon::prelude::*;

mod eval;
mod game;
mod gpu;
mod grad;
mod neural_network;
mod sim;
mod traits;
mod ui;

use game::cannon_shooter::{CannonShooter, View};
use grad::GradAgent;
use neural_network::neural_network_f::{NeuralNetwork, NeuralNetworkModel};
use neural_network::neuron::ActivationFunction as AF;
use sim::{Category, Scenario, HIT_RADIUS};
use traits::controler::Controller;
use ui::{
    chart, draw_network, with_alpha, Scale, Series, Ui, ACCENT, BORDER, GA_COLOR, GRAD_COLOR, GREEN, MUTED,
    ORANGE, PANEL_BG, TEXT,
};

// ---------------- Algoritmo genético ----------------
const PLAYERS: usize = 2000; // redes por geração (modo CPU)
const GPU_PLAYERS: usize = 20_000; // redes por geração quando a GPU treina o AG
const GPU_SCEN: usize = 256; // cenários por geração na GPU
const SHOWN: usize = 200; // redes do AG desenhadas na arena no modo GPU
const TIME_W: f32 = 5.0; // penalidade (px) por segundo de voo: favorece o tiro direto
const GENERATIONS: usize = 400; // duração do resfriamento (depois segue refinando)
const ROUNDS: usize = 16; // cenários por geração
const FRAMES_PER_ROUND: usize = 24; // passos com o alvo andando em cada cenário
const ELITE_FRACTION: f64 = 0.02;
const TOURNAMENT: usize = 4;
const MUTATION_RATE: f64 = 0.2;
const TEMP_START: f64 = 0.5; // temperatura (σ da mutação) no início...
const TEMP_END: f64 = 0.02; // ...e no fim do resfriamento
// ---------------- Gradiente ----------------
const GRAD_AGENTS: usize = 5; // inicializações aleatórias diferentes
const GRAD_STEPS: usize = 20; // passos de Adam por geração
const GRAD_BATCH: usize = 64;
const GRAD_POOL: usize = 256; // cenários novos por geração
const LR_START: f64 = 0.003;
const LR_END: f64 = 0.0003;
// ---------------- Comum ----------------
const HIDDEN: [usize; 2] = [32, 16];
const CURRICULUM_HIT: f64 = 0.6; // acerto no nível atual para subir a dificuldade
const CURRICULUM_STEP: f32 = 0.05;
const VALIDATION: usize = 1200; // mesmos cenários do treinador headless (seed igual)
const VALIDATION_SEED: u64 = 999_999;
const DRAWING: usize = 60;
const SPEEDS: [usize; 8] = [1, 2, 4, 8, 16, 32, 64, 0]; // passos por frame; 0 = máximo
const SAVE_GA: &str = "best_nn.bin";
const SAVE_GRAD: &str = "best_grad.bin";

fn window_conf() -> Conf {
    Conf {
        window_title: "Cannon AI".to_string(),
        fullscreen: true,
        window_resizable: false,
        ..Default::default()
    }
}

/// Fração do resfriamento (0 no início, 1 no fim).
fn progress(gen: usize) -> f64 {
    (gen as f64 / GENERATIONS as f64).min(1.0)
}

fn temperature(gen: usize) -> f64 {
    TEMP_START * (TEMP_END / TEMP_START).powf(progress(gen))
}

fn learning_rate(gen: usize) -> f64 {
    LR_START * (LR_END / LR_START).powf(progress(gen))
}

fn gaussian(rng: &mut StdRng) -> f64 {
    let u1: f64 = rng.random_range(f64::EPSILON..1.0);
    let u2: f64 = rng.random_range(0.0..1.0);
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

fn mutate(nn: &mut NeuralNetwork, rng: &mut StdRng, rate: f64, sigma: f64) {
    for w in nn.all_weights_mut() {
        if rng.random_bool(rate) {
            *w += sigma * gaussian(rng);
        }
    }
}

/// Elite + torneio + mutação gaussiana. `errors[i]` é o erro de `old[i]` (menor = melhor).
fn evolve(old: &[NeuralNetwork], errors: &[f64], sigma: f64, rng: &mut StdRng) -> Vec<NeuralNetwork> {
    let n = old.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| errors[a].total_cmp(&errors[b]));
    let elite = ((n as f64 * ELITE_FRACTION).ceil() as usize).clamp(2, n);
    let mut next: Vec<NeuralNetwork> = order[..elite].iter().map(|&i| old[i].clone()).collect();
    while next.len() < n {
        let parent = (0..TOURNAMENT)
            .map(|_| rng.random_range(0..n))
            .min_by(|&a, &b| errors[a].total_cmp(&errors[b]))
            .unwrap();
        let mut child = old[parent].clone();
        mutate(&mut child, rng, MUTATION_RATE, sigma);
        next.push(child);
    }
    next
}

fn controllers(nets: impl Iterator<Item = NeuralNetwork>) -> Vec<Box<dyn Controller>> {
    nets.map(|nn| Box::new(nn) as Box<dyn Controller>).collect()
}

fn arch_label(nn: &NeuralNetwork) -> String {
    let mut parts = vec![nn.layers[0].neurons[0].weights.len().to_string()];
    parts.extend(nn.layers.iter().map(|l| l.neurons.len().to_string()));
    parts.join(" → ")
}

fn fmt_rate(per_sec: f64) -> String {
    if per_sec >= 1_000_000.0 {
        format!("{:.1}M", per_sec / 1_000_000.0)
    } else if per_sec >= 1_000.0 {
        format!("{:.1}k", per_sec / 1_000.0)
    } else {
        format!("{per_sec:.0}")
    }
}

struct GenStats {
    ga_err: f32,
    ga_hit: f32,
    ga_median: f32,
    grad_err: f32,
    grad_hit: f32,
    grad_each_hit: Vec<f32>,
}

struct Best {
    hit: f64,
    err: f64,
    gen: usize,
}

struct Trainer {
    brains: Vec<NeuralNetwork>,
    agents: Vec<GradAgent>,
    rng: StdRng,
    val: Vec<Scenario>,
    gen: usize,
    round: usize,
    frame: usize,
    ga_level: f32,
    grad_level: f32,
    history: Vec<GenStats>,
    ga_best: Option<Best>,
    grad_best: Option<Best>,
    ga_stats: Option<eval::Stats>,
    grad_stats: Option<eval::Stats>,
    sim_secs: f64, // tempo simulando a geração atual (AG + 5 canhões do gradiente)
    ga_ms: f64,
    grad_ms: f64,
    toast: Option<(String, Color, Instant)>,
    gpu: Option<gpu::GpuEval>,
    pop_size: usize,
    template: NeuralNetwork,
}

impl Trainer {
    fn step(&mut self, game: &mut CannonShooter) {
        let t = Instant::now();
        game.step();
        self.sim_secs += t.elapsed().as_secs_f64();
        self.frame += 1;
        if self.frame >= FRAMES_PER_ROUND {
            self.frame = 0;
            self.round += 1;
            if self.round >= ROUNDS {
                self.end_generation(game);
            } else {
                game.next_round();
            }
        }
    }

    fn end_generation(&mut self, game: &mut CannonShooter) {
        // ================= AG =================
        let t_ga = Instant::now();
        let sigma = temperature(self.gen);
        let (median, champ_train_hit, champ, ga_st);
        if let Some(g) = self.gpu.as_mut() {
            // Modo GPU: a população inteira é avaliada e reproduzida na placa; a arena
            // mostra só as SHOWN melhores (que fazem parte da elite da próxima geração).
            let n = self.pop_size;
            let scen = eval::training_set(GPU_SCEN, self.ga_level, self.rng.random());
            let fit = g.evaluate_resident(&scen, TIME_W);
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&a, &b| fit[a].cost.total_cmp(&fit[b].cost));
            median = fit[order[n / 2]].err;
            champ_train_hit = fit[order[0]].hit;
            self.brains = g.download_many(&order[..SHOWN.min(n)], &self.template);
            (champ, ga_st) = self.brains[..8.min(self.brains.len())]
                .par_iter()
                .enumerate()
                .map(|(k, nn)| (k, eval::evaluate(nn, &self.val)))
                .min_by(|a, b| a.1.err.total_cmp(&b.1.err))
                .unwrap();
            let elite = ((n as f64 * ELITE_FRACTION).ceil() as usize).clamp(2, n);
            let mut parents: Vec<u32> = order[..elite].iter().map(|&i| i as u32).collect();
            parents.extend((elite..n).map(|_| {
                (0..TOURNAMENT)
                    .map(|_| self.rng.random_range(0..n))
                    .min_by(|&a, &b| fit[a].cost.total_cmp(&fit[b].cost))
                    .unwrap() as u32
            }));
            g.breed(&parents, elite, MUTATION_RATE, sigma, self.rng.random());
        } else {
            let errors = game.errors();
            let ranking = game.ranking();
            median = errors[ranking[ranking.len() / 2]];
            champ_train_hit = game.players[ranking[0]].cannon.hit_rate();
            // Os 8 melhores do treino disputam na validação (em paralelo).
            (champ, ga_st) = ranking
                .par_iter()
                .take(8)
                .map(|&i| (i, eval::evaluate(&self.brains[i], &self.val)))
                .min_by(|a, b| a.1.err.total_cmp(&b.1.err))
                .unwrap();
        }
        if self.ga_best.as_ref().map_or(true, |b| ga_st.err < b.err) {
            self.brains[champ].save_neural_network_bin(SAVE_GA).ok();
            self.ga_best = Some(Best { err: ga_st.err, hit: ga_st.hit, gen: self.gen });
            self.toast = Some((
                format!("AG: nova melhor rede · {:.1} px · {:.0}% · salva em {SAVE_GA}", ga_st.err, ga_st.hit * 100.0),
                GA_COLOR,
                Instant::now(),
            ));
        }
        if champ_train_hit >= CURRICULUM_HIT {
            self.ga_level = (self.ga_level + CURRICULUM_STEP).min(1.0);
        }
        if self.gpu.is_some() {
            self.ga_ms = t_ga.elapsed().as_secs_f64() * 1000.0;
        } else {
            self.brains = evolve(&self.brains, &game.errors(), sigma, &mut self.rng);
            self.ga_ms = (self.sim_secs + t_ga.elapsed().as_secs_f64()) * 1000.0;
        }

        // ============== Gradiente ==============
        let t_grad = Instant::now();
        let pool = eval::training_set(GRAD_POOL, self.grad_level, self.rng.random());
        let pre_hit = self
            .agents
            .par_iter()
            .map(|a| eval::evaluate(&a.nn, &pool).hit)
            .reduce(|| 0.0, f64::max);
        if pre_hit >= CURRICULUM_HIT {
            self.grad_level = (self.grad_level + CURRICULUM_STEP).min(1.0);
        }
        let lr = learning_rate(self.gen);
        for ag in self.agents.iter_mut() {
            ag.lr = lr;
            for _ in 0..GRAD_STEPS {
                let start = self.rng.random_range(0..=GRAD_POOL - GRAD_BATCH);
                ag.train_step(&pool[start..start + GRAD_BATCH]);
            }
        }
        let grad_all: Vec<eval::Stats> = self.agents.par_iter().map(|a| eval::evaluate(&a.nn, &self.val)).collect();
        let (gi, grad_st) = grad_all
            .iter()
            .copied()
            .enumerate()
            .min_by(|a, b| a.1.err.total_cmp(&b.1.err))
            .unwrap();
        if self.grad_best.as_ref().map_or(true, |b| grad_st.err < b.err) {
            self.agents[gi].nn.save_neural_network_bin(SAVE_GRAD).ok();
            self.grad_best = Some(Best { err: grad_st.err, hit: grad_st.hit, gen: self.gen });
            self.toast = Some((
                format!(
                    "Gradiente: nova melhor rede · {:.1} px · {:.0}% · salva em {SAVE_GRAD}",
                    grad_st.err,
                    grad_st.hit * 100.0
                ),
                GRAD_COLOR,
                Instant::now(),
            ));
        }
        self.grad_ms = t_grad.elapsed().as_secs_f64() * 1000.0;

        println!(
            "gen {:4} | AG val {:6.1}px {:5.1}% nível {:.2} σ {:.3} {:4.0}ms | gradiente val {:6.1}px {:5.1}% nível {:.2} lr {:.4} {:4.0}ms",
            self.gen,
            ga_st.err,
            ga_st.hit * 100.0,
            self.ga_level,
            sigma,
            self.ga_ms,
            grad_st.err,
            grad_st.hit * 100.0,
            self.grad_level,
            lr,
            self.grad_ms
        );
        self.history.push(GenStats {
            ga_err: ga_st.err as f32,
            ga_hit: (ga_st.hit * 100.0) as f32,
            ga_median: median as f32,
            grad_err: grad_st.err as f32,
            grad_hit: (grad_st.hit * 100.0) as f32,
            grad_each_hit: grad_all.iter().map(|s| (s.hit * 100.0) as f32).collect(),
        });
        self.ga_stats = Some(ga_st);
        self.grad_stats = Some(grad_st);

        // ============== Próxima geração ==============
        let rounds = eval::training_set(ROUNDS, self.ga_level, self.rng.random());
        game.restart(
            controllers(self.brains.iter().cloned()),
            controllers(self.agents.iter().map(|a| a.nn.clone())),
            rounds,
        );
        self.gen += 1;
        self.round = 0;
        self.frame = 0;
        self.sim_secs = 0.0;
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut rng = StdRng::seed_from_u64(::rand::random());

    let model = NeuralNetworkModel::new(
        sim::N_INPUTS,
        vec![HIDDEN[0], HIDDEN[1], sim::N_OUTPUTS],
        vec![AF::Relu, AF::Relu, AF::Tanh],
    );

    // GPU por padrão (--cpu volta ao modo antigo); --pop N muda o tamanho da população.
    let mut gpu = if args.iter().any(|a| a == "--cpu") { None } else { gpu::GpuEval::new() };
    let default_pop = if gpu.is_some() { GPU_PLAYERS } else { PLAYERS };
    let pop_size: usize = args
        .iter()
        .position(|a| a == "--pop")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default_pop);
    let gpu_name = gpu.as_ref().map(|g| g.adapter_name.clone());

    // --load arquivo.bin : a população do AG começa de uma rede salva
    let mut brains: Vec<NeuralNetwork> = match args.iter().position(|a| a == "--load") {
        Some(i) => {
            let base = NeuralNetwork::load_neural_network_bin(&args[i + 1]).expect("não abriu o .bin");
            assert_eq!(
                base.layers[0].neurons[0].weights.len(),
                sim::N_INPUTS,
                "essa rede é de uma versão antiga (entradas diferentes)"
            );
            (0..pop_size)
                .map(|k| {
                    let mut c = base.clone();
                    if k > 0 {
                        mutate(&mut c, &mut rng, MUTATION_RATE, 0.05);
                    }
                    c
                })
                .collect()
        }
        None => NeuralNetwork::many_from_model(&model, pop_size),
    };
    let agents: Vec<GradAgent> = (0..GRAD_AGENTS)
        .map(|_| {
            let mut a = GradAgent::new(model.generate(), &mut rng, LR_START);
            a.time_weight = TIME_W as f64;
            a
        })
        .collect();
    if let Some(g) = gpu.as_mut() {
        g.upload_population(&brains); // a população passa a morar na GPU
        brains.truncate(SHOWN); // na CPU ficam só as desenhadas
    }
    let template = brains[0].clone();
    let arch = arch_label(&brains[0]);

    let ui = Ui::new().await;
    let val = eval::validation_set(VALIDATION, VALIDATION_SEED);
    let rounds = eval::training_set(ROUNDS, 0.0, rng.random());
    let mut game = CannonShooter::new(
        controllers(brains.iter().cloned()),
        controllers(agents.iter().map(|a| a.nn.clone())),
        rounds,
    )
    .await;
    let mut tr = Trainer {
        brains,
        agents,
        rng,
        val,
        gen: 0,
        round: 0,
        frame: 0,
        ga_level: 0.0,
        grad_level: 0.0,
        history: Vec::new(),
        ga_best: None,
        grad_best: None,
        ga_stats: None,
        grad_stats: None,
        sim_secs: 0.0,
        ga_ms: 0.0,
        grad_ms: 0.0,
        toast: None,
        gpu,
        pop_size,
        template,
    };

    println!(
        "Treinando: AG {pop_size} redes ({}) + gradiente {GRAD_AGENTS} redes · {arch} · {} threads",
        gpu_name.as_deref().unwrap_or("CPU"),
        rayon::current_num_threads()
    );

    // --speed 1/2/4/.../64 ou --speed max (padrão x4)
    let mut speed_idx = match args.iter().position(|a| a == "--speed").and_then(|i| args.get(i + 1)) {
        Some(s) if s == "max" => SPEEDS.len() - 1,
        Some(s) => SPEEDS.iter().position(|&v| v.to_string() == *s).unwrap_or(2),
        None => 2,
    };
    let mut paused = false;
    let mut show_grad_net = false;
    let mut fps = 60.0f64;
    let mut steps_window = 0usize;
    let mut window_start = Instant::now();
    let mut steps_per_sec = 0.0f64;
    let in_labels: Vec<String> = sim::INPUT_LABELS.iter().map(|s| s.to_string()).collect();

    loop {
        // ---------- teclado ----------
        if is_key_pressed(KeyCode::Escape) {
            break;
        }
        if is_key_pressed(KeyCode::Space) {
            paused = !paused;
        }
        if is_key_pressed(KeyCode::G) {
            show_grad_net = !show_grad_net;
        }
        if is_key_pressed(KeyCode::Equal) || is_key_pressed(KeyCode::KpAdd) || is_key_pressed(KeyCode::Up) {
            speed_idx = (speed_idx + 1).min(SPEEDS.len() - 1);
        }
        if is_key_pressed(KeyCode::Minus) || is_key_pressed(KeyCode::KpSubtract) || is_key_pressed(KeyCode::Down) {
            speed_idx = speed_idx.saturating_sub(1);
        }
        if is_key_pressed(KeyCode::M) {
            speed_idx = SPEEDS.len() - 1;
        }

        // ---------- simulação ----------
        if !paused {
            let t0 = Instant::now();
            let mut n = 0;
            loop {
                tr.step(&mut game);
                n += 1;
                match SPEEDS[speed_idx] {
                    0 if t0.elapsed().as_secs_f64() < 0.013 => continue, // MÁX: ~13 ms por frame
                    0 => break,
                    limit if n < limit => continue,
                    _ => break,
                }
            }
            steps_window += n;
        }
        let dt = get_frame_time() as f64;
        if dt > 0.0 {
            fps = fps * 0.92 + (1.0 / dt) * 0.08;
        }
        if window_start.elapsed().as_secs_f64() >= 0.5 {
            steps_per_sec = steps_window as f64 / window_start.elapsed().as_secs_f64();
            steps_window = 0;
            window_start = Instant::now();
        }

        // ================= desenho =================
        let sw = screen_width();
        let sh = screen_height();
        let view = View::fit(sw, sh);
        clear_background(Color::new(0.035, 0.043, 0.06, 1.0));
        let ranking = game.ranking();
        game.draw(&ui, &view, &ranking, DRAWING, get_time());

        // Fundo do painel (metade de cima): cobre trajetórias que sobem além do mundo
        draw_rectangle(0.0, 0.0, sw, view.oy, Color::new(0.035, 0.043, 0.06, 1.0));
        draw_line(0.0, view.oy, sw, view.oy, 2.0, with_alpha(ACCENT, 0.35));

        let pad = 16.0;
        let ph = view.oy - 28.0;
        let row_h = 23.0;

        // ===== Coluna 1: treino =====
        let r = Rect::new(14.0, 14.0, 372.0, ph);
        let (x, w) = (r.x + pad, r.w - 2.0 * pad);
        let mut y = ui.panel(r, "CANNON AI  ·  TREINO");
        let (chip, chip_color) = if paused {
            ("PAUSADO", ORANGE)
        } else if tr.gen >= GENERATIONS {
            ("REFINANDO", GREEN)
        } else {
            ("TREINANDO", ACCENT)
        };
        ui.chip(chip, r.x + r.w - pad, r.y + 10.0, chip_color);
        y += 28.0;
        let gen_txt = format!("Geração {}", tr.gen);
        ui.bold(&gen_txt, x, y, 30.0, TEXT);
        ui.text(&format!("/ {GENERATIONS}"), x + ui.width(&gen_txt, 30.0, true) + 8.0, y, 17.0, MUTED);
        y += 12.0;
        let frac = (tr.round * FRAMES_PER_ROUND + tr.frame) as f32 / (ROUNDS * FRAMES_PER_ROUND) as f32;
        ui.bar(x, y, w, 5.0, frac, ACCENT);
        y += 20.0;
        ui.text(
            &format!("cenário {} de {} · passo {} de {}", tr.round + 1, ROUNDS, tr.frame + 1, FRAMES_PER_ROUND),
            x,
            y,
            14.0,
            MUTED,
        );
        y += 12.0;
        ui.separator(x, w, y);
        y += row_h;
        ui.row(x, w, y, "Algoritmo genético", &format!("{} redes", fmt_rate(tr.pop_size as f64)), GA_COLOR);
        y += row_h;
        ui.row(x, w, y, "Gradiente (Adam)", &format!("{GRAD_AGENTS} redes"), GRAD_COLOR);
        y += row_h;
        ui.row(x, w, y, "Arquitetura (as duas)", &arch, TEXT);
        y += row_h;
        let dev = gpu_name.as_deref().map_or("CPU (sem GPU)".to_string(), |n| n.replace(" (Vulkan)", "").replace("AMD Radeon ", ""));
        ui.row(x, w, y, "Treino do AG roda em", &dev, ACCENT);
        y += 12.0;
        ui.separator(x, w, y);
        y += row_h;
        let speed = match SPEEDS[speed_idx] {
            0 => "MÁXIMA".to_string(),
            s => format!("x{s}"),
        };
        ui.row(x, w, y, "Velocidade · FPS", &format!("{speed} · {fps:.0}"), ACCENT);
        y += row_h;
        ui.row(
            x,
            w,
            y,
            "Simulação",
            &format!(
                "{} passos/s · {} tiros/s",
                fmt_rate(steps_per_sec),
                fmt_rate(steps_per_sec * (tr.brains.len() + GRAD_AGENTS) as f64)
            ),
            TEXT,
        );
        y += row_h;
        let ga_dev = if tr.gpu.is_some() { "GPU" } else { "CPU" };
        ui.row(x, w, y, &format!("{ga_dev} por geração · AG"), &format!("{:.0} ms", tr.ga_ms), GA_COLOR);
        y += row_h;
        ui.row(x, w, y, "CPU por geração · gradiente", &format!("{:.0} ms", tr.grad_ms), GRAD_COLOR);
        y += 12.0;
        ui.separator(x, w, y);
        y += row_h;
        let sigma = temperature(tr.gen);
        ui.row(x, w, y, "Temperatura do AG (σ)", &format!("{sigma:.3}"), ORANGE);
        y += 8.0;
        ui.bar(x, y, w, 3.0, ((sigma / TEMP_END).ln() / (TEMP_START / TEMP_END).ln()) as f32, ORANGE);
        y += row_h;
        ui.row(x, w, y, "Taxa de aprendizado (lr)", &format!("{:.4}", learning_rate(tr.gen)), GRAD_COLOR);
        y += row_h;
        ui.row(
            x,
            w,
            y,
            "Mutação · elite · torneio",
            &format!("{:.0}% · {:.0}% · {TOURNAMENT}", MUTATION_RATE * 100.0, ELITE_FRACTION * 100.0),
            TEXT,
        );
        y += row_h;
        ui.row(x, w, y, "Gradiente: passos × lote", &format!("{GRAD_STEPS} × {GRAD_BATCH}"), TEXT);

        // ===== Coluna 2: AG × gradiente =====
        let r = Rect::new(398.0, 14.0, 420.0, ph);
        let (x, w) = (r.x + pad, r.w - 2.0 * pad);
        let half = w / 2.0;
        let x2 = x + half + 8.0;
        let mut y = ui.panel(r, &format!("AG × GRADIENTE  ·  VALIDAÇÃO ({VALIDATION} CENÁRIOS FIXOS)"));
        y += 10.0;
        ui.bold("ALGORITMO GENÉTICO", x, y, 13.0, GA_COLOR);
        ui.bold("GRADIENTE (melhor de 5)", x2, y, 13.0, GRAD_COLOR);
        y += 34.0;
        let big = |s: &Option<eval::Stats>| s.map(|s| format!("{:.1} px", s.err)).unwrap_or_else(|| "—".into());
        let hits = |s: &Option<eval::Stats>| {
            s.map(|s| format!("{:.1}% de acertos", s.hit * 100.0)).unwrap_or_else(|| "aguardando...".into())
        };
        ui.bold(&big(&tr.ga_stats), x, y, 30.0, GA_COLOR);
        ui.bold(&big(&tr.grad_stats), x2, y, 30.0, GRAD_COLOR);
        y += 22.0;
        ui.text(&hits(&tr.ga_stats), x, y, 16.0, TEXT);
        ui.text(&hits(&tr.grad_stats), x2, y, 16.0, TEXT);
        y += 26.0;
        let best = |b: &Option<Best>| {
            b.as_ref()
                .map(|b| format!("melhor: {:.0}% (ger. {})", b.hit * 100.0, b.gen))
                .unwrap_or_else(|| "melhor: —".into())
        };
        ui.text(&best(&tr.ga_best), x, y, 14.0, MUTED);
        ui.text(&best(&tr.grad_best), x2, y, 14.0, MUTED);
        y += 22.0;
        ui.text(&format!("dificuldade {:.0}%", tr.ga_level * 100.0), x, y, 14.0, MUTED);
        ui.text(&format!("dificuldade {:.0}%", tr.grad_level * 100.0), x2, y, 14.0, MUTED);
        y += 7.0;
        ui.bar(x, y, half - 12.0, 4.0, tr.ga_level, GA_COLOR);
        ui.bar(x2, y, half - 8.0, 4.0, tr.grad_level, GRAD_COLOR);
        y += 18.0;
        ui.separator(x, w, y);
        y += 22.0;
        ui.bold("ACERTOS POR TIPO DE CENÁRIO", x, y, 13.0, ACCENT);
        y += 8.0;
        let bar_x = x + 132.0;
        let bar_w = w - 132.0 - 92.0;
        let pct = |v: f64| if v.is_finite() { format!("{:.0}%", v * 100.0) } else { "—".into() };
        for c in Category::ALL {
            y += 27.0;
            let ci = c.index();
            ui.text(c.label(), x, y, 14.0, TEXT);
            let ga_v = tr.ga_stats.map(|s| s.cat_hit[ci]).unwrap_or(f64::NAN);
            let gr_v = tr.grad_stats.map(|s| s.cat_hit[ci]).unwrap_or(f64::NAN);
            ui.bar(bar_x, y - 13.0, bar_w, 6.0, ga_v.max(0.0) as f32, GA_COLOR);
            ui.bar(bar_x, y - 5.0, bar_w, 6.0, gr_v.max(0.0) as f32, GRAD_COLOR);
            ui.text_right(&pct(ga_v), x + w - 46.0, y, 14.0, GA_COLOR, true);
            ui.text_right(&pct(gr_v), x + w, y, 14.0, GRAD_COLOR, true);
        }
        y += 14.0;
        ui.separator(x, w, y);
        y += 22.0;
        let grad_leader_idx = game.grad_leader();
        {
            let gl = &game.players[ranking[0]].cannon;
            ui.text("tiro atual", x, y, 14.0, MUTED);
            ui.text_right(
                &format!("{:.0}° · força {:.0} · erro {:.0} px", gl.angle.to_degrees(), gl.shoot_force, gl.last_error.min(9999.0)),
                x + w,
                y,
                14.0,
                GA_COLOR,
                true,
            );
        }
        if let Some(gi) = grad_leader_idx {
            let gl = &game.grad_players[gi].cannon;
            y += 20.0;
            ui.text_right(
                &format!("{:.0}° · força {:.0} · erro {:.0} px", gl.angle.to_degrees(), gl.shoot_force, gl.last_error.min(9999.0)),
                x + w,
                y,
                14.0,
                GRAD_COLOR,
                true,
            );
        }

        // ===== Coluna 3: gráficos =====
        let cx = 830.0;
        let cw = 540.0;
        let chart_h = (ph - 12.0) / 2.0;
        let ga_e: Vec<f32> = tr.history.iter().map(|h| h.ga_err).collect();
        let gr_e: Vec<f32> = tr.history.iter().map(|h| h.grad_err).collect();
        let med_e: Vec<f32> = tr.history.iter().map(|h| h.ga_median).collect();
        let ga_h: Vec<f32> = tr.history.iter().map(|h| h.ga_hit).collect();
        let gr_h: Vec<f32> = tr.history.iter().map(|h| h.grad_hit).collect();
        let each: Vec<Vec<f32>> = (0..GRAD_AGENTS)
            .map(|k| tr.history.iter().map(|h| h.grad_each_hit.get(k).copied().unwrap_or(f32::NAN)).collect())
            .collect();
        chart(
            &ui,
            Rect::new(cx, 14.0, cw, chart_h),
            "ERRO MÉDIO NA VALIDAÇÃO  (PX, LOG)",
            &[
                Series { label: "mediana do AG (treino)", values: &med_e, color: with_alpha(MUTED, 0.6), width: 1.0, tag: false },
                Series { label: "AG", values: &ga_e, color: GA_COLOR, width: 2.5, tag: true },
                Series { label: "gradiente", values: &gr_e, color: GRAD_COLOR, width: 2.5, tag: true },
            ],
            Scale::Log,
            " px",
            Some((HIT_RADIUS, "raio de acerto")),
        );
        let mut hit_series: Vec<Series> = each
            .iter()
            .map(|v| Series { label: "", values: v, color: with_alpha(GRAD_COLOR, 0.22), width: 1.0, tag: false })
            .collect();
        hit_series.push(Series { label: "AG", values: &ga_h, color: GA_COLOR, width: 2.5, tag: true });
        hit_series.push(Series {
            label: "gradiente (melhor; linhas finas = as 5 redes)",
            values: &gr_h,
            color: GRAD_COLOR,
            width: 2.5,
            tag: true,
        });
        chart(
            &ui,
            Rect::new(cx, 14.0 + chart_h + 12.0, cw, chart_h),
            "ACERTOS NA VALIDAÇÃO  (%)",
            &hit_series,
            Scale::Linear { min: 0.0, max: 100.0, ticks: &[0.0, 25.0, 50.0, 75.0, 100.0] },
            "%",
            None,
        );

        // ===== Coluna 4: rede ao vivo =====
        let nr = Rect::new(1382.0, 14.0, sw - 1382.0 - 14.0, ph);
        let use_grad = show_grad_net && grad_leader_idx.is_some();
        let (title, color) = if use_grad {
            ("REDE DO GRADIENTE (MELHOR)  ·  AO VIVO  ·  G alterna", GRAD_COLOR)
        } else {
            ("REDE DO LÍDER DO AG  ·  AO VIVO  ·  G alterna", GA_COLOR)
        };
        let player = if use_grad {
            &mut game.grad_players[grad_leader_idx.unwrap()]
        } else {
            &mut game.players[ranking[0]]
        };
        let out_labels = vec![
            format!("ângulo {:.0}°", player.cannon.angle.to_degrees()),
            format!("força {:.0}", player.cannon.shoot_force),
        ];
        if let Some(nn) = player.controller.network() {
            let nn: &NeuralNetwork = nn;
            draw_network(&ui, nn, nr, title, &in_labels, &out_labels, color);
        }

        // ===== Sobreposições na arena =====
        let label = format!("cenário {}/{}  ·  {}", tr.round + 1, ROUNDS, game.scenario.label());
        let lw = ui.width(&label, 15.0, true) + 28.0;
        draw_rectangle(14.0, view.oy + 12.0, lw, 30.0, with_alpha(PANEL_BG, 0.85));
        ui.bold(&label, 28.0, view.oy + 32.0, 15.0, TEXT);

        let legend = [
            ("AG (outros)", Color::new(1.0, 0.97, 0.85, 0.8)),
            ("gradiente", GRAD_COLOR),
            ("AG (líder)", GA_COLOR),
        ];
        let lw: f32 = legend.iter().map(|(n, _)| ui.width(n, 14.0, false) + 44.0).sum::<f32>() + 12.0;
        let lr = Rect::new(sw - 14.0 - lw, view.oy + 12.0, lw, 30.0);
        draw_rectangle(lr.x, lr.y, lr.w, lr.h, with_alpha(PANEL_BG, 0.85));
        let mut lx = lr.x + 14.0;
        for (name, c) in legend {
            draw_line(lx, lr.y + 15.0, lx + 20.0, lr.y + 15.0, 3.0, c);
            ui.text(name, lx + 26.0, lr.y + 20.0, 14.0, TEXT);
            lx += ui.width(name, 14.0, false) + 44.0;
        }

        let help = "Espaço  pausar      + / −  velocidade      M  máxima      G  rede exibida      Esc  sair";
        let hw = ui.width(help, 15.0, false) + 32.0;
        let hr = Rect::new(sw / 2.0 - hw / 2.0, sh - 44.0, hw, 32.0);
        draw_rectangle(hr.x, hr.y, hr.w, hr.h, with_alpha(PANEL_BG, 0.9));
        draw_rectangle_lines(hr.x, hr.y, hr.w, hr.h, 1.0, BORDER);
        ui.text(help, hr.x + 16.0, hr.y + 22.0, 15.0, MUTED);

        if let Some((msg, c, t)) = &tr.toast {
            let age = t.elapsed().as_secs_f32();
            if age < 3.0 {
                let a = (3.0 - age).min(1.0);
                let w = ui.width(msg, 17.0, true) + 40.0;
                let r = Rect::new(sw / 2.0 - w / 2.0, view.oy + 52.0, w, 36.0);
                draw_rectangle(r.x, r.y, r.w, r.h, with_alpha(PANEL_BG, 0.92 * a));
                draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.5, with_alpha(*c, a));
                ui.bold(msg, r.x + 20.0, r.y + 24.0, 17.0, with_alpha(*c, a));
            }
        }

        next_frame().await;
    }
}
