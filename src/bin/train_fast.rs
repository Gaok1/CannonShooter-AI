//! Treinador headless e multithread: algoritmo genético (AG) e gradiente lado a lado,
//! com obstáculos e currículo, usando a mesma física do jogo (src/sim.rs).
//!
//!   cargo run --release --bin train_fast -- [--gens 300] [--pop 1500] [--scen 256]
//!       [--hidden 32,16] [--grad 5] [--grad-steps 20] [--batch 64] [--lr 0.003]
//!       [--out trained_fast.bin] [--seed 42]
//!   cargo run --release --bin train_fast -- --eval arquivo.bin

#[path = "../neural_network"]
mod neural_network {
    pub mod layers;
    pub mod neural_network_f;
    pub mod neuron;
}
#[path = "../eval.rs"]
mod eval;
#[path = "../grad.rs"]
mod grad;
#[path = "../gpu.rs"]
mod gpu;
#[path = "../sim.rs"]
mod sim;

use neural_network::neural_network_f::{NeuralNetwork, NeuralNetworkModel};
use neural_network::neuron::ActivationFunction as AF;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;
use sim::{Category, P};
use std::time::Instant;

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

fn arg<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn arg_str(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// Erro médio de uma rede em cenários de treino (1 tiro por cenário).
fn train_error(nn: &mut NeuralNetwork, set: &[sim::Scenario], buf: &mut Vec<P>, time_w: f32) -> (f64, f64) {
    let (mut e, mut h) = (0.0, 0usize);
    for sc in set {
        let (a, f) = eval::policy(nn, &sim::encode(sc.target, &sc.obstacles));
        let (d, cost) = sim::shot_cost(a, f, sc, sc.target, buf, time_w);
        e += cost as f64;
        h += (d <= sim::HIT_RADIUS) as usize;
    }
    (e / set.len() as f64, h as f64 / set.len() as f64)
}

fn print_categories(name: &str, st: &eval::Stats) {
    let parts: Vec<String> = Category::ALL
        .iter()
        .map(|c| format!("{} {:.0}%", c.label(), st.cat_hit[c.index()] * 100.0))
        .collect();
    println!("  {name:9} {}", parts.join(" | "));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t_setup = Instant::now();
    let val = eval::validation_set(1200, 999_999);

    if let Some(path) = arg_str(&args, "--eval") {
        let nn = NeuralNetwork::load_neural_network_bin(&path).expect("não abriu o .bin");
        let st = eval::evaluate(&nn, &val);
        println!("{path}: erro {:.1}px  acertos {:.1}%", st.err, st.hit * 100.0);
        print_categories("", &st);
        return;
    }

    let pop_size: usize = arg(&args, "--pop", 1500);
    let gens: usize = arg(&args, "--gens", 300);
    let n_scen: usize = arg(&args, "--scen", 256);
    let n_grad: usize = arg(&args, "--grad", 5);
    let grad_steps: usize = arg(&args, "--grad-steps", 20);
    let batch: usize = arg(&args, "--batch", 64);
    let lr: f64 = arg(&args, "--lr", 0.003);
    let smooth: f64 = arg(&args, "--smooth", 0.0); // σ do gradiente suavizado (0 = local)
    let smooth_n: usize = arg(&args, "--smooth-n", 8);
    let ga_xavier = args.iter().any(|a| a == "--ga-xavier"); // AG começa com pesos pequenos
    let sigma_end: f64 = arg(&args, "--sigma-end", 0.02);
    let sigma_start: f64 = arg(&args, "--sigma-start", 0.5);
    let mut_rate: f64 = arg(&args, "--mut-rate", 0.2); // fração dos pesos mutados por filho
    let smooth_anneal = args.iter().any(|a| a == "--smooth-anneal");
    let use_gpu = args.iter().any(|a| a == "--gpu"); // avalia a população do AG na GPU
    let time_w: f32 = arg(&args, "--time-w", 0.0); // px de custo por segundo de voo
    let seed: u64 = arg(&args, "--seed", 42);
    let out = arg_str(&args, "--out").unwrap_or_else(|| "trained_fast.bin".into());
    let mut rng = StdRng::seed_from_u64(seed);

    let mut sizes: Vec<usize> = arg_str(&args, "--hidden")
        .unwrap_or_else(|| "32,16".into())
        .split(',')
        .map(|x| x.trim().parse().expect("--hidden ex: 32,16"))
        .collect();
    let mut acts = vec![AF::Relu; sizes.len()];
    sizes.push(sim::N_OUTPUTS);
    acts.push(AF::Tanh);
    let model = NeuralNetworkModel::new(sim::N_INPUTS, sizes, acts);

    let mut pop = NeuralNetwork::many_from_model(&model, pop_size);
    if ga_xavier {
        pop.iter_mut().for_each(|nn| grad::xavier_init(nn, &mut rng));
    }
    let mut agents: Vec<grad::GradAgent> =
        (0..n_grad)
            .map(|_| {
                let mut a = grad::GradAgent::new(model.generate(), &mut rng, lr);
                a.smooth_sigma = smooth;
                a.smooth_samples = smooth_n;
                a
            })
            .collect();
    let elite_n = (pop_size / 50).max(2);
    let mut gpu = if use_gpu {
        let g = gpu::GpuEval::new().expect("nenhuma GPU utilizável (DX12/Vulkan)");
        println!("GPU: {}", g.adapter_name);
        Some(g)
    } else {
        None
    };
    agents.iter_mut().for_each(|a| a.time_weight = time_w as f64);

    // Confere a GPU contra a CPU na mesma população e nos mesmos cenários.
    if args.iter().any(|a| a == "--gpu-check") {
        let g = gpu.as_mut().expect("--gpu-check precisa de --gpu");
        for level in [0.0f32, 1.0] {
            let scen = eval::training_set(n_scen, level, 7);
            let tc = Instant::now();
            let cpu: Vec<(f64, f64)> =
                pop.par_iter_mut().map_init(Vec::new, |buf, nn| train_error(nn, &scen, buf, time_w)).collect();
            let t_cpu = tc.elapsed().as_secs_f64() * 1000.0;
            g.evaluate(&pop, &scen, time_w); // aquece (compila o shader)
            let tg = Instant::now();
            let gp = g.evaluate(&pop, &scen, time_w);
            let t_gpu = tg.elapsed().as_secs_f64() * 1000.0;
            let max_cost = cpu.iter().zip(&gp).map(|(c, g)| (c.0 - g.cost).abs()).fold(0.0, f64::max);
            let max_hit = cpu.iter().zip(&gp).map(|(c, g)| (c.1 - g.hit).abs()).fold(0.0, f64::max);
            let rank_cpu = (0..pop_size).min_by(|&a, &b| cpu[a].0.total_cmp(&cpu[b].0)).unwrap();
            let rank_gpu = (0..pop_size).min_by(|&a, &b| gp[a].cost.total_cmp(&gp[b].cost)).unwrap();
            println!(
                "nível {level}: {} redes x {} cenários | CPU {t_cpu:.0} ms, GPU {t_gpu:.0} ms ({:.1}x) | dif. máx custo {max_cost:.3} px, acertos {max_hit:.4} | campeão CPU #{rank_cpu} GPU #{rank_gpu}",
                pop_size,
                n_scen,
                t_cpu / t_gpu
            );
        }
        return;
    }

    println!(
        "pop={pop_size} gens={gens} cenários/geração={n_scen} rede={:?} | gradiente: {n_grad} redes, {grad_steps} passos x lote {batch}, lr {lr} | {} threads | validação pronta em {:.1}s",
        model.hidden_layers_sizes,
        rayon::current_num_threads(),
        t_setup.elapsed().as_secs_f64()
    );

    if let Some(g) = gpu.as_mut() {
        g.upload_population(&pop); // daqui em diante a população mora na GPU
    }
    let t0 = Instant::now();
    let mut level = 0.0f32; // currículo do AG
    let mut grad_level = 0.0f32; // currículo do gradiente
    let mut best_val = f64::MAX;
    let (mut t_ga, mut t_grad) = (0.0f64, 0.0f64);

    for gen in 0..gens {
        let scen = eval::training_set(n_scen, level, rng.random());

        // ---------- AG ----------
        let tg = Instant::now();
        let fit: Vec<(f64, f64)> = match gpu.as_mut() {
            Some(g) => g.evaluate_resident(&scen, time_w).iter().map(|f| (f.cost, f.hit)).collect(),
            None => pop
                .par_iter_mut()
                .map_init(Vec::new, |buf, nn| train_error(nn, &scen, buf, time_w))
                .collect(),
        };
        let mut order: Vec<usize> = (0..pop_size).collect();
        order.sort_by(|&a, &b| fit[a].0.total_cmp(&fit[b].0));
        let sigma = sigma_start * (sigma_end / sigma_start).powf((gen as f64 / gens as f64).min(1.0));
        // Pais: a elite (copiada igual) + torneio de 4 para o resto.
        let mut parents: Vec<usize> = order[..elite_n].to_vec();
        parents.extend((elite_n..pop_size).map(|_| {
            (0..4).map(|_| rng.random_range(0..pop_size)).min_by(|&a, &b| fit[a].0.total_cmp(&fit[b].0)).unwrap()
        }));
        let champ_train_hit = fit[order[0]].1;
        let champion = match gpu.as_mut() {
            Some(g) => {
                let mut c = pop[0].clone();
                g.download(order[0], &mut c);
                let p32: Vec<u32> = parents.iter().map(|&p| p as u32).collect();
                g.breed(&p32, elite_n, mut_rate, sigma, rng.random());
                c
            }
            None => {
                let champion = pop[order[0]].clone();
                let seeds: Vec<u64> = (0..pop_size).map(|_| rng.random()).collect();
                pop = parents
                    .par_iter()
                    .enumerate()
                    .map(|(i, &p)| {
                        let mut c = pop[p].clone();
                        if i >= elite_n {
                            mutate(&mut c, &mut StdRng::seed_from_u64(seeds[i]), mut_rate, sigma);
                        }
                        c
                    })
                    .collect();
                champion
            }
        };
        t_ga += tg.elapsed().as_secs_f64();

        // ---------- Gradiente (cenários do seu próprio nível de currículo) ----------
        let td = Instant::now();
        let gscen = eval::training_set(n_scen, grad_level, rng.random());
        let pre_hit = agents.iter().map(|a| eval::evaluate(&a.nn, &gscen).hit).fold(0.0, f64::max);
        let lr_now = lr * 0.1f64.powf((gen as f64 / gens as f64).min(1.0));
        for ag in agents.iter_mut() {
            ag.lr = lr_now;
            // Suavização resfriada: σ cai linearmente até 0; abaixo de 0.004 usa o gradiente local.
            let s = if smooth_anneal { smooth * (1.0 - gen as f64 / gens as f64) } else { smooth };
            ag.smooth_sigma = if s < 0.004 { 0.0 } else { s };
            for _ in 0..grad_steps {
                let start = rng.random_range(0..n_scen.saturating_sub(batch).max(1));
                ag.train_step(&gscen[start..(start + batch).min(n_scen)]);
            }
        }
        t_grad += td.elapsed().as_secs_f64();

        // Currículo separado: cada método sobe quando acerta bem o próprio nível.
        if champ_train_hit >= 0.6 {
            level = (level + 0.05).min(1.0);
        }
        if pre_hit >= 0.6 {
            grad_level = (grad_level + 0.05).min(1.0);
        }

        if gen % 10 == 0 || gen + 1 == gens {
            let ga = eval::evaluate(&champion, &val);
            let gr: Vec<eval::Stats> = agents.iter().map(|a| eval::evaluate(&a.nn, &val)).collect();
            let gb = gr.iter().min_by(|a, b| a.err.total_cmp(&b.err)).unwrap();
            if ga.err < best_val {
                best_val = ga.err;
                champion.save_neural_network_bin(&out).unwrap();
            }
            let grad_hits: Vec<String> = gr.iter().map(|s| format!("{:.0}", s.hit * 100.0)).collect();
            println!(
                "gen {gen:4} | nível AG {level:.2} grad {grad_level:.2} | AG val {:6.1}px {:5.1}% | gradiente melhor {:6.1}px {:5.1}% (5 redes: {}%) | AG {:.0}s grad {:.0}s",
                ga.err,
                ga.hit * 100.0,
                gb.err,
                gb.hit * 100.0,
                grad_hits.join("/"),
                t_ga,
                t_grad
            );
            if gen + 1 == gens {
                println!("\nAcertos por tipo (validação, 1200 cenários na dificuldade máxima):");
                print_categories("AG", &ga);
                print_categories("gradiente", gb);
            }
        }
    }
    println!("\nFim em {:.0}s. Melhor rede do AG salva em {out}", t0.elapsed().as_secs_f64());
}
