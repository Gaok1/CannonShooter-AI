//! Simulação pura (sem macroquad): mundo, obstáculos, trajetória com colisão,
//! sensores da rede, geração de cenários com currículo e oráculo.
//!
//! É usada pelo jogo (src/main.rs) e pelo treinador headless (src/bin/train_fast.rs),
//! então os dois sempre treinam exatamente o mesmo problema.

use rand::Rng;

// ---------------- Mundo ----------------
pub const WORLD_W: f32 = 3840.0;
pub const WORLD_H: f32 = 1080.0;
pub const GROUND_Y: f32 = 985.0;
pub const GRAVITY: f32 = 200.0;

// ---------------- Canhão ----------------
pub const MIN_FORCE: f32 = 700.0;
pub const MAX_FORCE: f32 = 900.0;
pub const MIN_ROTATION: f32 = -1.5;
pub const MAX_ROTATION: f32 = 1.5;
/// Eixo de rotação do cano (fica no chão).
pub const PIVOT: P = P { x: 312.0, y: 960.0 };
/// Comprimento do cano: o tiro sai daqui.
pub const MUZZLE_LEN: f32 = 70.0;

// ---------------- Avaliação ----------------
pub const HIT_RADIUS: f32 = 25.0;
/// Erro máximo contado por frame, para um frame horrível não dominar a média.
pub const ERROR_CLIP: f32 = 600.0;
const TRAJ_DT: f32 = 0.066;
const TRAJ_MAX_STEPS: usize = 240;
/// Topo "infinito" do teto/marquise.
pub const SKY_TOP: f32 = -4000.0;
/// Distância mínima entre o alvo e qualquer obstáculo.
const TARGET_CLEARANCE: f32 = 45.0;

// ---------------- Rede ----------------
pub const MAX_OBSTACLES: usize = 2;
pub const N_INPUTS: usize = 2 + 5 * MAX_OBSTACLES;
pub const N_OUTPUTS: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P {
    pub x: f32,
    pub y: f32,
}

impl P {
    pub const fn new(x: f32, y: f32) -> Self {
        P { x, y }
    }
    fn lerp(a: P, b: P, u: f32) -> P {
        P::new(a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * u)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Muro,
    Teto,
    Bloco,
    Protecao,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Muro, Kind::Teto, Kind::Bloco, Kind::Protecao];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Muro => "muro",
            Kind::Teto => "teto",
            Kind::Bloco => "bloco",
            Kind::Protecao => "proteção",
        }
    }
}

/// Obstáculo retangular. y0 = topo, y1 = base (y cresce para baixo).
#[derive(Clone, Copy, Debug)]
pub struct Obstacle {
    pub kind: Kind,
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

impl Obstacle {
    fn near(&self, p: P, margin: f32) -> bool {
        p.x > self.x0 - margin && p.x < self.x1 + margin && p.y > self.y0 - margin && p.y < self.y1 + margin
    }

    /// Entrada do segmento a->b no retângulo (Liang–Barsky): fração u em [0,1].
    fn hit(&self, a: P, b: P) -> Option<f32> {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let (mut u0, mut u1) = (0.0f32, 1.0f32);
        for (p, q) in [
            (-dx, a.x - self.x0),
            (dx, self.x1 - a.x),
            (-dy, a.y - self.y0),
            (dy, self.y1 - a.y),
        ] {
            if p == 0.0 {
                if q < 0.0 {
                    return None;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    u0 = u0.max(r);
                } else {
                    u1 = u1.min(r);
                }
                if u0 > u1 {
                    return None;
                }
            }
        }
        Some(u0)
    }
}

/// Categoria do cenário, para as estatísticas por tipo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Livre,
    Muro,
    Teto,
    Bloco,
    Protecao,
    Combo,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Livre,
        Category::Muro,
        Category::Teto,
        Category::Bloco,
        Category::Protecao,
        Category::Combo,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Category::Livre => "sem obstáculo",
            Category::Muro => "muro frontal",
            Category::Teto => "teto",
            Category::Bloco => "bloco flutuante",
            Category::Protecao => "alvo protegido",
            Category::Combo => "dois obstáculos",
        }
    }
    pub fn index(self) -> usize {
        Category::ALL.iter().position(|&c| c == self).unwrap()
    }
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub target: P,
    pub obstacles: Vec<Obstacle>,
}

impl Scenario {
    pub fn category(&self) -> Category {
        match self.obstacles.as_slice() {
            [] => Category::Livre,
            [o] => match o.kind {
                Kind::Muro => Category::Muro,
                Kind::Teto => Category::Teto,
                Kind::Bloco => Category::Bloco,
                Kind::Protecao => Category::Protecao,
            },
            _ => Category::Combo,
        }
    }

    pub fn label(&self) -> String {
        if self.obstacles.is_empty() {
            return "sem obstáculo".into();
        }
        self.obstacles.iter().map(|o| o.kind.label()).collect::<Vec<_>>().join(" + ")
    }

    /// O alvo pode estar em `p`? (dentro da área e longe dos obstáculos)
    pub fn target_ok(&self, p: P) -> bool {
        p.x > 600.0
            && p.x < WORLD_W - 80.0
            && p.y > 60.0
            && p.y < GROUND_Y - 40.0
            && self.obstacles.iter().all(|o| !o.near(p, TARGET_CLEARANCE))
    }
}

/// Ponta do cano para um ângulo (0 = para cima, positivo = para a direita).
pub fn muzzle(angle: f32) -> P {
    P::new(PIVOT.x + MUZZLE_LEN * angle.sin(), PIVOT.y - MUZZLE_LEN * angle.cos())
}

/// Ângulo e força a partir das saídas tanh da rede.
pub fn decode(out0: f64, out1: f64) -> (f32, f32) {
    let angle = out0.clamp(-1.0, 1.0) as f32 * MAX_ROTATION;
    let force = MIN_FORCE + (out1.clamp(-1.0, 1.0) as f32 + 1.0) * 0.5 * (MAX_FORCE - MIN_FORCE);
    (angle, force)
}

/// Calcula a trajetória em `out` (começa na ponta do cano). Para no chão, fora do
/// mundo ou no primeiro obstáculo. Devolve true se foi bloqueada por um obstáculo.
pub fn trajectory(angle: f32, force: f32, obstacles: &[Obstacle], out: &mut Vec<P>) -> bool {
    out.clear();
    let p0 = muzzle(angle);
    let (vx, vy) = (force * angle.sin(), -force * angle.cos());
    out.push(p0);
    let mut prev = p0;
    for k in 1..=TRAJ_MAX_STEPS {
        let t = k as f32 * TRAJ_DT;
        let p = P::new(p0.x + vx * t, p0.y + vy * t + 0.5 * GRAVITY * t * t);
        let hit = obstacles
            .iter()
            .filter_map(|o| o.hit(prev, p))
            .fold(None, |acc: Option<f32>, u| Some(acc.map_or(u, |a| a.min(u))));
        if let Some(u) = hit {
            out.push(P::lerp(prev, p, u));
            return true;
        }
        if p.y >= GROUND_Y {
            let u = (GROUND_Y - prev.y) / (p.y - prev.y);
            out.push(P::lerp(prev, p, u));
            return false;
        }
        out.push(p);
        if p.x < -200.0 || p.x > WORLD_W + 200.0 {
            return false;
        }
        prev = p;
    }
    false
}

/// Menor distância do alvo até a trajetória (contando os segmentos, não só os pontos).
pub fn min_distance(path: &[P], target: P) -> f32 {
    closest(path, target).0
}

/// (menor distância, tempo de voo em segundos até o ponto mais próximo do alvo).
pub fn closest(path: &[P], target: P) -> (f32, f32) {
    let mut best = f32::MAX;
    let mut best_t = 0.0;
    for (i, w) in path.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        let u = if len2 > 0.0 {
            (((target.x - a.x) * dx + (target.y - a.y) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (cx, cy) = (a.x + dx * u - target.x, a.y + dy * u - target.y);
        let d = (cx * cx + cy * cy).sqrt();
        if d < best {
            best = d;
            best_t = (i as f32 + u) * TRAJ_DT;
        }
    }
    (best, best_t)
}

/// Erro de um tiro (ângulo, força) num cenário com o alvo em `target`.
pub fn shot_error(angle: f32, force: f32, sc: &Scenario, target: P, buf: &mut Vec<P>) -> f32 {
    trajectory(angle, force, &sc.obstacles, buf);
    min_distance(buf, target)
}

/// Custo de treino: erro (cortado) + `time_weight` px por segundo de voo até o alvo.
/// Com um peso pequeno, desempata a favor do tiro direto; a parábola só ganha quando
/// algo bloqueia o caminho. A validação continua usando só o erro.
pub fn shot_cost(angle: f32, force: f32, sc: &Scenario, target: P, buf: &mut Vec<P>, time_weight: f32) -> (f32, f32) {
    trajectory(angle, force, &sc.obstacles, buf);
    let (d, t) = closest(buf, target);
    (d, d.min(ERROR_CLIP) + time_weight * t)
}

/// Entradas da rede: alvo relativo ao canhão + até 2 obstáculos (ordenados por x),
/// cada um como [existe, x0, x1, topo, base], normalizados pelo tamanho do mundo.
pub fn encode(target: P, obstacles: &[Obstacle]) -> [f64; N_INPUTS] {
    let mut v = [0.0f64; N_INPUTS];
    v[0] = ((target.x - PIVOT.x) / WORLD_W) as f64;
    v[1] = ((target.y - PIVOT.y) / WORLD_H) as f64;
    let mut obs: Vec<&Obstacle> = obstacles.iter().collect();
    obs.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    for (k, o) in obs.iter().take(MAX_OBSTACLES).enumerate() {
        let b = 2 + 5 * k;
        v[b] = 1.0;
        v[b + 1] = ((o.x0 - PIVOT.x) / WORLD_W) as f64;
        v[b + 2] = ((o.x1 - PIVOT.x) / WORLD_W) as f64;
        v[b + 3] = ((o.y0.max(0.0) - PIVOT.y) / WORLD_H) as f64;
        v[b + 4] = ((o.y1 - PIVOT.y) / WORLD_H) as f64;
    }
    v
}

pub const INPUT_LABELS: [&str; N_INPUTS] = [
    "alvo dx", "alvo dy", "obs1 existe", "obs1 x0", "obs1 x1", "obs1 topo", "obs1 base", "obs2 existe",
    "obs2 x0", "obs2 x1", "obs2 topo", "obs2 base",
];

/// Melhor erro possível (busca em grade de ângulo × força). Usado para só aceitar
/// cenários que têm solução e como "teto teórico".
pub fn oracle(sc: &Scenario, buf: &mut Vec<P>) -> f32 {
    let mut best = f32::MAX;
    for ai in 0..150 {
        let angle = 0.01 + ai as f32 * 0.01;
        for fi in 0..=10 {
            let force = MIN_FORCE + fi as f32 * (MAX_FORCE - MIN_FORCE) / 10.0;
            best = best.min(shot_error(angle, force, sc, sc.target, buf));
            if best < 3.0 {
                return best;
            }
        }
    }
    best
}

fn build<R: Rng + ?Sized>(rng: &mut R, kind: Kind, t: P, s: f32) -> Option<Obstacle> {
    let gap = t.x - PIVOT.x;
    let o = match kind {
        Kind::Muro => {
            if gap < 650.0 {
                return None;
            }
            let x0 = rng.random_range(PIVOT.x + 250.0..t.x - 300.0);
            let w = rng.random_range(50.0..110.0);
            let h = rng.random_range(120.0..120.0 + 620.0 * s);
            Obstacle { kind, x0, x1: x0 + w, y0: GROUND_Y - h, y1: GROUND_Y }
        }
        Kind::Teto => {
            if gap < 650.0 || t.y < 260.0 {
                return None;
            }
            let x0 = rng.random_range(PIVOT.x + 180.0..t.x - 300.0);
            let w = rng.random_range(300.0..300.0 + 1000.0 * s);
            let lowest = (t.y - 90.0).min(620.0);
            let bottom = 160.0 + rng.random_range(0.0..1.0f32) * s * (lowest - 160.0).max(0.0);
            Obstacle { kind, x0, x1: (x0 + w).min(WORLD_W - 60.0), y0: SKY_TOP, y1: bottom }
        }
        Kind::Bloco => {
            if gap < 600.0 {
                return None;
            }
            let w = rng.random_range(100.0..100.0 + 260.0 * s);
            let h = rng.random_range(100.0..100.0 + 260.0 * s);
            let cx = rng.random_range(PIVOT.x + 300.0..t.x - 150.0);
            let cy = rng.random_range(220.0..GROUND_Y - 220.0);
            Obstacle { kind, x0: cx - w / 2.0, x1: cx + w / 2.0, y0: cy - h / 2.0, y1: cy + h / 2.0 }
        }
        Kind::Protecao => {
            let x1 = t.x - 50.0 - rng.random_range(0.0..80.0);
            let w = rng.random_range(40.0..90.0);
            let top = t.y - 40.0 - rng.random_range(0.0..1.0f32) * 280.0 * s;
            if top > GROUND_Y - 40.0 || x1 - w < PIVOT.x + 250.0 {
                return None;
            }
            Obstacle { kind, x0: x1 - w, x1, y0: top.max(80.0), y1: GROUND_Y }
        }
    };
    Some(o)
}

/// Sorteia um cenário com solução. `level` (0..1) é o currículo: chance e tamanho
/// dos obstáculos crescem com ele.
pub fn random_scenario<R: Rng + ?Sized>(rng: &mut R, level: f32, buf: &mut Vec<P>) -> Scenario {
    let level = level.clamp(0.0, 1.0);
    let s = 0.35 + 0.65 * level;
    for _ in 0..60 {
        let target = P::new(
            rng.random_range(700.0..WORLD_W - 150.0),
            rng.random_range(150.0..GROUND_Y - 60.0),
        );
        let mut sc = Scenario { target, obstacles: Vec::new() };
        if rng.random_range(0.0..1.0f32) < 0.85 * level {
            let n = if rng.random_range(0.0..1.0f32) < 0.3 * level { 2 } else { 1 };
            let mut kinds = Kind::ALL.to_vec();
            for _ in 0..n {
                let k = kinds.remove(rng.random_range(0..kinds.len()));
                if let Some(o) = build(rng, k, target, s) {
                    sc.obstacles.push(o);
                }
            }
        }
        if !sc.target_ok(target) {
            continue;
        }
        if oracle(&sc, buf) <= 12.0 {
            return sc;
        }
    }
    let mut sc = Scenario { target: P::new(1800.0, 600.0), obstacles: Vec::new() };
    sc.target = P::new(rng.random_range(800.0..3000.0), rng.random_range(300.0..800.0));
    sc
}
