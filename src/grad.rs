//! Treino por gradiente "através da física".
//!
//! A rede não recebe a resposta certa. Para cada tiro, medimos no simulador quanto o
//! erro muda se o ângulo/força mexer um pouco (diferenças finitas: dL/dângulo,
//! dL/dforça) e retropropagamos esse sinal pela rede (backprop + Adam). Ou seja: o
//! mesmo objetivo do algoritmo genético, otimizado por descida de gradiente.

use rand::Rng;
use rayon::prelude::*;

use crate::neural_network::neural_network_f::NeuralNetwork;
use crate::neural_network::neuron::ActivationFunction as AF;
use crate::sim::{self, Scenario, P};

const EPS_ANGLE: f32 = 0.003; // rad
const EPS_FORCE: f32 = 1.0;
const LOSS_SCALE: f32 = 20.0; // L = ln(1 + d/20): sensível perto do alvo, estável longe
const CLIP_NORM: f64 = 5.0;
const BETA1: f64 = 0.9;
const BETA2: f64 = 0.999;

fn activate(f: AF, z: f64) -> f64 {
    match f {
        AF::Relu => z.max(0.0),
        AF::Tanh => z.tanh(),
        AF::Sigmoid => 1.0 / (1.0 + (-z).exp()),
        AF::Linear => z,
        AF::Perceptron => (z > 0.0) as u8 as f64,
    }
}

/// Derivada da ativação, dado z (pré-ativação) e a = f(z).
fn derivative(f: AF, z: f64, a: f64) -> f64 {
    match f {
        AF::Relu => (z > 0.0) as u8 as f64,
        AF::Tanh => 1.0 - a * a,
        AF::Sigmoid => a * (1.0 - a),
        AF::Linear => 1.0,
        AF::Perceptron => 0.0,
    }
}

pub fn n_params(nn: &NeuralNetwork) -> usize {
    nn.layers
        .iter()
        .map(|l| l.neurons.iter().map(|n| n.weights.len() + 1).sum::<usize>())
        .sum()
}

/// Inicialização Xavier (pesos pequenos, bias 0): bem melhor para gradiente que U(-1,1).
pub fn xavier_init<R: Rng + ?Sized>(nn: &mut NeuralNetwork, rng: &mut R) {
    for layer in nn.layers.iter_mut() {
        let fan_out = layer.neurons.len() as f64;
        for neuron in layer.neurons.iter_mut() {
            let fan_in = neuron.weights.len() as f64;
            let lim = (6.0 / (fan_in + fan_out)).sqrt();
            for w in neuron.weights.iter_mut() {
                *w = rng.random_range(-lim..lim);
            }
            neuron.bias = 0.0;
        }
    }
}

/// Forward guardando ativações (acts[0] = entrada) e pré-ativações por camada.
fn forward(nn: &NeuralNetwork, x: &[f64]) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let mut acts = vec![x.to_vec()];
    let mut pres = Vec::with_capacity(nn.layers.len());
    for layer in &nn.layers {
        let input = acts.last().unwrap();
        let mut pre = Vec::with_capacity(layer.neurons.len());
        let mut out = Vec::with_capacity(layer.neurons.len());
        for n in &layer.neurons {
            let z = n.weights.iter().zip(input).map(|(w, v)| w * v).sum::<f64>() + n.bias;
            pre.push(z);
            out.push(activate(n.activation_function, z));
        }
        pres.push(pre);
        acts.push(out);
    }
    (acts, pres)
}

/// Acumula em `grad` (ordem de all_weights_mut: camada -> neurônio -> pesos, bias).
fn backward(nn: &NeuralNetwork, acts: &[Vec<f64>], pres: &[Vec<f64>], dout: &[f64], grad: &mut [f64]) {
    let mut offsets = Vec::with_capacity(nn.layers.len());
    let mut off = 0;
    for l in &nn.layers {
        offsets.push(off);
        off += l.neurons.iter().map(|n| n.weights.len() + 1).sum::<usize>();
    }

    let last = nn.layers.len() - 1;
    let mut delta: Vec<f64> = nn.layers[last]
        .neurons
        .iter()
        .enumerate()
        .map(|(i, n)| dout[i] * derivative(n.activation_function, pres[last][i], acts[last + 1][i]))
        .collect();

    for l in (0..=last).rev() {
        let layer = &nn.layers[l];
        let input = &acts[l];
        let mut idx = offsets[l];
        for (ni, n) in layer.neurons.iter().enumerate() {
            for (wi, _) in n.weights.iter().enumerate() {
                grad[idx + wi] += delta[ni] * input[wi];
            }
            grad[idx + n.weights.len()] += delta[ni];
            idx += n.weights.len() + 1;
        }
        if l > 0 {
            let prev = &nn.layers[l - 1];
            delta = (0..input.len())
                .map(|i| {
                    let s: f64 = layer.neurons.iter().zip(&delta).map(|(n, d)| n.weights[i] * d).sum();
                    s * derivative(prev.neurons[i].activation_function, pres[l - 1][i], input[i])
                })
                .collect();
        }
    }
}

fn loss(d: f32) -> f32 {
    (1.0 + d / LOSS_SCALE).ln()
}

/// Perda de um tiro em função das saídas brutas da rede (o0, o1 em [-1, 1]).
fn output_loss(o0: f64, o1: f64, sc: &Scenario, buf: &mut Vec<P>, tw: f32) -> f32 {
    let (a, f) = sim::decode(o0, o1);
    shot_loss(a, f, sc, buf, tw)
}

/// L = ln(1 + (distância + tw·tempo_de_voo) / 20).
fn shot_loss(a: f32, f: f32, sc: &Scenario, buf: &mut Vec<P>, tw: f32) -> f32 {
    sim::trajectory(a, f, &sc.obstacles, buf);
    let (d, t) = sim::closest(buf, sc.target);
    loss(d + tw * t)
}

/// dL/d(o0, o1) por diferenças finitas minúsculas: só enxerga a vizinhança imediata.
fn local_gradient(o: [f64; 2], sc: &Scenario, buf: &mut Vec<P>, tw: f32) -> [f64; 2] {
    let (a, f) = sim::decode(o[0], o[1]);
    let mut err = |a: f32, f: f32| shot_loss(a, f, sc, buf, tw);
    let da = (err(a + EPS_ANGLE, f) - err(a - EPS_ANGLE, f)) / (2.0 * EPS_ANGLE);
    let df = (err(a, f + EPS_FORCE) - err(a, f - EPS_FORCE)) / (2.0 * EPS_FORCE);
    // Regra da cadeia através do decode (ângulo = 1.5·o0, força = 700 + 100·(o1+1)).
    [(da * sim::MAX_ROTATION) as f64, (df * (sim::MAX_FORCE - sim::MIN_FORCE) * 0.5) as f64]
}

/// Gradiente da perda *suavizada* (média sob ruído gaussiano de desvio `sigma` nas
/// saídas), com amostras antitéticas. Enxerga além das descontinuidades das colisões,
/// então não fica preso em "bater no teto o mais perto possível do alvo".
fn smoothed_gradient(o: [f64; 2], sigma: f64, samples: usize, seed: u64, sc: &Scenario, buf: &mut Vec<P>, tw: f32) -> [f64; 2] {
    use rand::SeedableRng;
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
    let mut g = [0.0f64; 2];
    for _ in 0..samples {
        let e = [gauss(&mut rng), gauss(&mut rng)];
        let lp = output_loss(o[0] + sigma * e[0], o[1] + sigma * e[1], sc, buf, tw) as f64;
        let lm = output_loss(o[0] - sigma * e[0], o[1] - sigma * e[1], sc, buf, tw) as f64;
        let k = (lp - lm) / (2.0 * sigma * samples as f64);
        g[0] += k * e[0];
        g[1] += k * e[1];
    }
    g
}

fn gauss<R: Rng + ?Sized>(rng: &mut R) -> f64 {
    let u1: f64 = rng.random_range(f64::EPSILON..1.0);
    let u2: f64 = rng.random_range(0.0..1.0);
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

/// Uma rede treinada por gradiente, com o estado do Adam.
pub struct GradAgent {
    pub nn: NeuralNetwork,
    m: Vec<f64>,
    v: Vec<f64>,
    t: i32,
    pub lr: f64,
    pub last_loss: f64,
    /// 0 = diferenças finitas locais; > 0 = gradiente suavizado com esse desvio.
    pub smooth_sigma: f64,
    pub smooth_samples: usize,
    /// Penalidade por segundo de voo (px), igual à do AG.
    pub time_weight: f64,
}

impl GradAgent {
    pub fn new<R: Rng + ?Sized>(mut nn: NeuralNetwork, rng: &mut R, lr: f64) -> Self {
        xavier_init(&mut nn, rng);
        let n = n_params(&nn);
        GradAgent {
            nn,
            m: vec![0.0; n],
            v: vec![0.0; n],
            t: 0,
            lr,
            last_loss: f64::NAN,
            smooth_sigma: 0.0,
            smooth_samples: 8,
            time_weight: 0.0,
        }
    }

    /// Um passo de Adam num lote de cenários (calculado em paralelo).
    pub fn train_step(&mut self, batch: &[Scenario]) {
        let n = n_params(&self.nn);
        let nn = &self.nn;
        let (sigma, samples, step_seed) = (self.smooth_sigma, self.smooth_samples, self.t as u64 * 1_000_003);
        let tw = self.time_weight as f32;
        let (grad, loss_sum) = batch
            .par_iter()
            .enumerate()
            .fold(
                || (vec![0.0f64; n], 0.0f64, Vec::<P>::with_capacity(256)),
                |(mut g, mut ls, mut buf), (i, sc)| {
                    let x = sim::encode(sc.target, &sc.obstacles);
                    let (acts, pres) = forward(nn, &x);
                    let out = acts.last().unwrap();
                    let o = [out[0], out[1]];
                    ls += output_loss(o[0], o[1], sc, &mut buf, tw) as f64;
                    let dout = if sigma > 0.0 {
                        smoothed_gradient(o, sigma, samples, step_seed + i as u64, sc, &mut buf, tw)
                    } else {
                        local_gradient(o, sc, &mut buf, tw)
                    };
                    backward(nn, &acts, &pres, &dout, &mut g);
                    (g, ls, buf)
                },
            )
            .map(|(g, ls, _)| (g, ls))
            .reduce(
                || (vec![0.0f64; n], 0.0),
                |(mut a, la), (b, lb)| {
                    a.iter_mut().zip(&b).for_each(|(x, y)| *x += y);
                    (a, la + lb)
                },
            );

        let bs = batch.len().max(1) as f64;
        let mut grad: Vec<f64> = grad.into_iter().map(|g| g / bs).collect();
        let norm = grad.iter().map(|g| g * g).sum::<f64>().sqrt();
        if norm > CLIP_NORM {
            grad.iter_mut().for_each(|g| *g *= CLIP_NORM / norm);
        }

        self.t += 1;
        let (c1, c2) = (1.0 - BETA1.powi(self.t), 1.0 - BETA2.powi(self.t));
        for (i, w) in self.nn.all_weights_mut().into_iter().enumerate() {
            self.m[i] = BETA1 * self.m[i] + (1.0 - BETA1) * grad[i];
            self.v[i] = BETA2 * self.v[i] + (1.0 - BETA2) * grad[i] * grad[i];
            *w -= self.lr * (self.m[i] / c1) / ((self.v[i] / c2).sqrt() + 1e-8);
        }
        self.last_loss = loss_sum / bs;
    }
}
