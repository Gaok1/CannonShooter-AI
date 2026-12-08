use ::rand::random_range;
use macroquad::prelude::*;
use rayon::prelude::*;

use super::cannon::{Cannon, HIT_RADIUS, MAX_FORCE, MAX_ROTATION, MIN_FORCE, MIN_ROTATION};
use crate::sim::{self, Kind, Scenario, P, PIVOT, WORLD_H, WORLD_W};
use crate::traits::controler::{CannonAction, Controller};
use crate::ui::{with_alpha, Ui, GA_COLOR, GRAD_COLOR, RED};

const TARGET_STEP: f32 = 10.0;
const TILE: f32 = 64.0; // tamanho de um ladrilho de textura, em unidades do mundo

/// Une o controlador (rede) e o canhão.
pub struct Player {
    pub controller: Box<dyn Controller>,
    pub cannon: Cannon,
}

pub struct Sprites {
    background: Texture2D,
    brick: Texture2D,
    stone: Texture2D,
    barrel: Texture2D,
    base: Texture2D,
    bullseye: Texture2D,
    ball: Texture2D,
}

impl Sprites {
    pub async fn load() -> Self {
        let l = |p: &'static str| async move {
            let t = load_texture(p).await.unwrap_or_else(|e| panic!("faltou {p}: {e}"));
            t.set_filter(FilterMode::Linear);
            t
        };
        Sprites {
            background: l("sprite/background.png").await,
            brick: l("sprite/brick.png").await,
            stone: l("sprite/stone.png").await,
            barrel: l("sprite/cannon_barrel.png").await,
            base: l("sprite/cannon_base.png").await,
            bullseye: l("sprite/bullseye.png").await,
            ball: l("sprite/ball.png").await,
        }
    }
}

/// Conversão mundo -> tela (o mundo inteiro cabe na largura da tela, colado embaixo).
#[derive(Clone, Copy)]
pub struct View {
    pub scale: f32,
    pub oy: f32,
}

impl View {
    pub fn fit(sw: f32, sh: f32) -> Self {
        let scale = sw / WORLD_W;
        View { scale, oy: sh - WORLD_H * scale }
    }
    pub fn p(&self, p: P) -> Vec2 {
        vec2(p.x * self.scale, self.oy + p.y * self.scale)
    }
    pub fn s(&self, v: f32) -> f32 {
        v * self.scale
    }
}

/// Aplica as ações de um controlador ao canhão.
pub fn apply_actions(cannon: &mut Cannon, actions: Vec<CannonAction>) {
    for action in actions {
        match action {
            CannonAction::Angle(a) => cannon.angle = a.clamp(MIN_ROTATION, MAX_ROTATION),
            CannonAction::Force(f) => cannon.shoot_force = f.clamp(MIN_FORCE, MAX_FORCE),
            CannonAction::Shoot => cannon.consume_ammo(),
        }
    }
}

pub struct CannonShooter {
    sprites: Sprites,
    pub scenario: Scenario,
    pub target: P,
    queue: Vec<Scenario>,
    /// População do AG, na mesma ordem de `brains` no main.rs (nunca reordenamos).
    pub players: Vec<Player>,
    /// Redes treinadas por gradiente (só jogam; não entram na seleção do AG).
    pub grad_players: Vec<Player>,
}

fn make_players(controllers: Vec<Box<dyn Controller>>) -> Vec<Player> {
    controllers
        .into_iter()
        .map(|controller| Player { controller, cannon: Cannon::new() })
        .collect()
}

impl CannonShooter {
    pub async fn new(
        ga: Vec<Box<dyn Controller>>,
        grad: Vec<Box<dyn Controller>>,
        rounds: Vec<Scenario>,
    ) -> Self {
        let mut game = Self {
            sprites: Sprites::load().await,
            scenario: Scenario { target: P::new(2000.0, 500.0), obstacles: Vec::new() },
            target: P::new(2000.0, 500.0),
            queue: Vec::new(),
            players: make_players(ga),
            grad_players: make_players(grad),
        };
        game.queue = rounds;
        game.next_round();
        game
    }

    /// Nova geração: troca os controladores, zera os canhões e carrega as rodadas.
    pub fn restart(&mut self, ga: Vec<Box<dyn Controller>>, grad: Vec<Box<dyn Controller>>, rounds: Vec<Scenario>) {
        assert_eq!(self.players.len(), ga.len());
        self.players = make_players(ga);
        self.grad_players = make_players(grad);
        self.queue = rounds;
        self.next_round();
    }

    /// Próximo cenário da fila (mesmo para todos os canhões: comparação justa).
    pub fn next_round(&mut self) {
        if let Some(sc) = self.queue.pop() {
            self.target = sc.target;
            self.scenario = sc;
        }
        for p in self.players.iter_mut().chain(self.grad_players.iter_mut()) {
            p.cannon.ammo = 3;
        }
    }

    /// Um passo para todos os canhões (AG + gradiente), em paralelo.
    pub fn step(&mut self) {
        let inputs = sim::encode(self.target, &self.scenario.obstacles);
        let sc = &self.scenario;
        let target = self.target;
        self.players
            .par_iter_mut()
            .chain(self.grad_players.par_iter_mut())
            .for_each(|p| {
                let actions = p.controller.get_output(&inputs);
                apply_actions(&mut p.cannon, actions);
                p.cannon.shoot_and_record(sc, target);
            });
        self.move_target();
    }

    /// Passeio aleatório do alvo, sem entrar em obstáculos nem sair da área.
    fn move_target(&mut self) {
        let mut t = self.target;
        match random_range(0..4) {
            0 => t.x += TARGET_STEP,
            1 => t.x -= TARGET_STEP,
            2 => t.y += TARGET_STEP,
            _ => t.y -= TARGET_STEP,
        }
        if self.scenario.target_ok(t) {
            self.target = t;
        }
    }

    /// Índices do AG do menor para o maior erro médio (sem reordenar `players`).
    pub fn ranking(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.players.len()).collect();
        idx.sort_by(|&a, &b| {
            self.players[a].cannon.mean_error().total_cmp(&self.players[b].cannon.mean_error())
        });
        idx
    }

    /// Melhor rede do gradiente nesta geração (menor erro médio até agora).
    pub fn grad_leader(&self) -> Option<usize> {
        (0..self.grad_players.len()).min_by(|&a, &b| {
            self.grad_players[a]
                .cannon
                .mean_error()
                .total_cmp(&self.grad_players[b].cannon.mean_error())
        })
    }

    pub fn errors(&self) -> Vec<f64> {
        self.players.iter().map(|p| p.cannon.mean_error()).collect()
    }

    // ------------------------------------------------------------------ desenho

    fn draw_tiled(tex: &Texture2D, r: Rect, tile: f32) {
        let (tw, th) = (tex.width(), tex.height());
        let mut y = r.y;
        while y < r.y + r.h - 0.5 {
            let h = (r.y + r.h - y).min(tile);
            let mut x = r.x;
            while x < r.x + r.w - 0.5 {
                let w = (r.x + r.w - x).min(tile);
                draw_texture_ex(
                    tex,
                    x,
                    y,
                    WHITE,
                    DrawTextureParams {
                        dest_size: Some(vec2(w, h)),
                        source: Some(Rect::new(0.0, 0.0, tw * w / tile, th * h / tile)),
                        ..Default::default()
                    },
                );
                x += tile;
            }
            y += tile;
        }
    }

    fn draw_path(v: &View, path: &[P], color: Color, thickness: f32) {
        for w in path.windows(2) {
            let (a, b) = (v.p(w[0]), v.p(w[1]));
            draw_line(a.x, a.y, b.x, b.y, thickness, color);
        }
    }

    /// Ponto a uma fração `u` (0..1) do comprimento da trajetória.
    fn point_along(path: &[P], u: f32) -> Option<P> {
        if path.len() < 2 {
            return None;
        }
        let f = u.clamp(0.0, 1.0) * (path.len() - 1) as f32;
        let i = (f as usize).min(path.len() - 2);
        let k = f - i as f32;
        Some(P::new(
            path[i].x + (path[i + 1].x - path[i].x) * k,
            path[i].y + (path[i + 1].y - path[i].y) * k,
        ))
    }

    fn draw_barrel(&self, v: &View, angle: f32, tint: Color) {
        let pivot = v.p(PIVOT);
        let (w, h) = (v.s(32.0), v.s(100.0));
        draw_texture_ex(
            &self.sprites.barrel,
            pivot.x - v.s(16.0),
            pivot.y - v.s(72.0),
            tint,
            DrawTextureParams {
                dest_size: Some(vec2(w, h)),
                rotation: angle,
                pivot: Some(pivot),
                ..Default::default()
            },
        );
    }

    fn draw_ball(&self, v: &View, path: &[P], u: f32, glow: Color) {
        if let Some(p) = Self::point_along(path, u) {
            let c = v.p(p);
            let r = v.s(9.0);
            draw_circle(c.x, c.y, r * 2.2, with_alpha(glow, 0.25));
            draw_texture_ex(
                &self.sprites.ball,
                c.x - r,
                c.y - r,
                WHITE,
                DrawTextureParams { dest_size: Some(vec2(2.0 * r, 2.0 * r)), ..Default::default() },
            );
        }
    }

    /// Desenha a arena: cenário, obstáculos, trajetórias e canhão.
    pub fn draw(&self, ui: &Ui, v: &View, ranking: &[usize], n_draw: usize, time: f64) {
        draw_texture_ex(
            &self.sprites.background,
            0.0,
            v.oy,
            WHITE,
            DrawTextureParams { dest_size: Some(vec2(v.s(WORLD_W), v.s(WORLD_H))), ..Default::default() },
        );

        // Obstáculos
        for o in &self.scenario.obstacles {
            let tex = match o.kind {
                Kind::Muro | Kind::Protecao => &self.sprites.brick,
                Kind::Teto | Kind::Bloco => &self.sprites.stone,
            };
            let a = v.p(P::new(o.x0, o.y0.max(-20.0)));
            let b = v.p(P::new(o.x1, o.y1));
            let r = Rect::new(a.x, a.y, b.x - a.x, b.y - a.y);
            draw_rectangle(r.x + 4.0, r.y + 4.0, r.w, r.h, Color::new(0.0, 0.0, 0.0, 0.18));
            Self::draw_tiled(tex, r, v.s(TILE));
            draw_rectangle_lines(r.x, r.y, r.w, r.h, 2.0, Color::new(0.1, 0.08, 0.08, 0.7));
            let label = o.kind.label();
            let ly = if o.kind == Kind::Teto { r.y + r.h + 16.0 } else { r.y - 6.0 };
            ui.text_center(label, r.x + r.w / 2.0, ly, 13.0, Color::new(0.1, 0.12, 0.16, 0.85), true);
        }

        // Trajetórias do AG (as melhores, do pior para o melhor)
        let shown = &ranking[..n_draw.min(ranking.len())];
        for (rank, &i) in shown.iter().enumerate().skip(1).rev() {
            let fade = 1.0 - rank as f32 / shown.len() as f32;
            Self::draw_path(v, &self.players[i].cannon.trajectory, Color::new(1.0, 0.97, 0.85, 0.06 + 0.2 * fade), 1.2);
        }
        // Gradiente: as 5 redes em magenta, a melhor mais forte
        let grad_best = self.grad_leader();
        for (i, p) in self.grad_players.iter().enumerate() {
            if Some(i) != grad_best {
                Self::draw_path(v, &p.cannon.trajectory, with_alpha(GRAD_COLOR, 0.45), 1.6);
            }
        }
        if let Some(i) = grad_best {
            let path = &self.grad_players[i].cannon.trajectory;
            Self::draw_path(v, path, with_alpha(GRAD_COLOR, 0.3), 6.0);
            Self::draw_path(v, path, GRAD_COLOR, 2.6);
        }
        // Líder do AG
        if let Some(&leader) = shown.first() {
            let path = &self.players[leader].cannon.trajectory;
            Self::draw_path(v, path, with_alpha(GA_COLOR, 0.3), 6.0);
            Self::draw_path(v, path, GA_COLOR, 2.6);
        }

        // Alvo + raio de acerto
        let t = v.p(self.target);
        let hr = v.s(HIT_RADIUS);
        draw_circle(t.x, t.y, hr, Color::new(1.0, 0.25, 0.25, 0.14));
        draw_circle_lines(t.x, t.y, hr, 1.5, with_alpha(RED, 0.9));
        let ts = v.s(40.0);
        draw_texture_ex(
            &self.sprites.bullseye,
            t.x - ts / 2.0,
            t.y - ts / 2.0,
            WHITE,
            DrawTextureParams { dest_size: Some(vec2(ts, ts)), ..Default::default() },
        );

        // Balas voando nas trajetórias dos líderes
        let u = (time * 0.6).fract() as f32;
        if let Some(i) = grad_best {
            self.draw_ball(v, &self.grad_players[i].cannon.trajectory, u, GRAD_COLOR);
        }
        if let Some(&leader) = shown.first() {
            self.draw_ball(v, &self.players[leader].cannon.trajectory, u, GA_COLOR);
        }

        // Canhão: canos fantasmas do AG, cano do gradiente, cano do líder e a carreta
        for &i in shown.iter().skip(1).take(8).rev() {
            self.draw_barrel(v, self.players[i].cannon.angle, Color::new(1.0, 1.0, 1.0, 0.18));
        }
        if let Some(i) = grad_best {
            self.draw_barrel(v, self.grad_players[i].cannon.angle, Color::new(1.0, 0.55, 0.95, 0.75));
        }
        if let Some(&leader) = shown.first() {
            self.draw_barrel(v, self.players[leader].cannon.angle, WHITE);
        }
        let base = v.p(P::new(PIVOT.x - 100.0, PIVOT.y - 45.0));
        draw_texture_ex(
            &self.sprites.base,
            base.x,
            base.y,
            WHITE,
            DrawTextureParams { dest_size: Some(vec2(v.s(150.0), v.s(70.0))), ..Default::default() },
        );
    }
}
