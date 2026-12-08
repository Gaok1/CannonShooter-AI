//! Ligação rede <-> simulação: política, conjunto de validação e estatísticas.

use rand::rngs::StdRng;
use rand::SeedableRng;
use rayon::prelude::*;

use crate::neural_network::neural_network_f::NeuralNetwork;
use crate::sim::{self, Category, Scenario, P};

/// (ângulo, força) que a rede escolhe para estas entradas.
pub fn policy(nn: &mut NeuralNetwork, x: &[f64]) -> (f32, f32) {
    nn.feed(x);
    let o = nn.get_output().unwrap();
    sim::decode(o[0], o[1])
}

/// Cenários fixos (sempre os mesmos) na dificuldade máxima, gerados em paralelo.
pub fn validation_set(n: usize, seed: u64) -> Vec<Scenario> {
    (0..n)
        .into_par_iter()
        .map(|i| {
            let mut rng = StdRng::seed_from_u64(seed.wrapping_add(i as u64 * 7919));
            let mut buf = Vec::new();
            sim::random_scenario(&mut rng, 1.0, &mut buf)
        })
        .collect()
}

/// Cenários de treino num nível de currículo, gerados em paralelo.
pub fn training_set(n: usize, level: f32, seed: u64) -> Vec<Scenario> {
    validation_set_at(n, level, seed)
}

fn validation_set_at(n: usize, level: f32, seed: u64) -> Vec<Scenario> {
    (0..n)
        .into_par_iter()
        .map(|i| {
            let mut rng = StdRng::seed_from_u64(seed.wrapping_add(i as u64 * 104_729));
            let mut buf = Vec::new();
            sim::random_scenario(&mut rng, level, &mut buf)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub err: f64,
    pub hit: f64,
    pub cat_hit: [f64; 6],
    pub cat_n: [u32; 6],
}

/// Um tiro por cenário; erro médio (cortado em ERROR_CLIP), acertos e acertos por tipo.
pub fn evaluate(nn: &NeuralNetwork, set: &[Scenario]) -> Stats {
    let mut nn = nn.clone();
    let mut buf: Vec<P> = Vec::with_capacity(256);
    let mut st = Stats::default();
    let mut cat_hits = [0u32; 6];
    for sc in set {
        let (a, f) = policy(&mut nn, &sim::encode(sc.target, &sc.obstacles));
        let d = sim::shot_error(a, f, sc, sc.target, &mut buf);
        st.err += d.min(sim::ERROR_CLIP) as f64;
        let c = sc.category().index();
        st.cat_n[c] += 1;
        if d <= sim::HIT_RADIUS {
            st.hit += 1.0;
            cat_hits[c] += 1;
        }
    }
    let n = set.len().max(1) as f64;
    st.err /= n;
    st.hit /= n;
    for c in 0..6 {
        st.cat_hit[c] = if st.cat_n[c] > 0 { cat_hits[c] as f64 / st.cat_n[c] as f64 } else { f64::NAN };
    }
    st
}

pub fn category_counts(set: &[Scenario]) -> [u32; 6] {
    let mut c = [0u32; 6];
    for sc in set {
        c[Category::index(sc.category())] += 1;
    }
    c
}
