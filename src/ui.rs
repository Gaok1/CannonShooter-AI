//! Interface da tela de treino: painéis, gráficos e desenho da rede.

use macroquad::prelude::*;

use crate::neural_network::neural_network_f::NeuralNetwork;

pub const PANEL_BG: Color = Color::new(0.055, 0.065, 0.09, 0.86);
pub const BORDER: Color = Color::new(1.0, 1.0, 1.0, 0.10);
pub const GRID: Color = Color::new(1.0, 1.0, 1.0, 0.07);
pub const TEXT: Color = Color::new(0.93, 0.95, 0.98, 1.0);
pub const MUTED: Color = Color::new(0.58, 0.63, 0.71, 1.0);
pub const ACCENT: Color = Color::new(0.33, 0.78, 1.0, 1.0);
pub const GOLD: Color = Color::new(1.0, 0.84, 0.30, 1.0);
pub const ORANGE: Color = Color::new(1.0, 0.58, 0.28, 1.0);
pub const GREEN: Color = Color::new(0.36, 0.88, 0.56, 1.0);
pub const RED: Color = Color::new(1.0, 0.36, 0.36, 1.0);
/// Cor do algoritmo genético e do gradiente em toda a tela (arena, números, gráficos).
pub const GA_COLOR: Color = Color::new(1.0, 0.80, 0.25, 1.0);
pub const GRAD_COLOR: Color = Color::new(0.96, 0.36, 0.86, 1.0);
const NODE_DARK: Color = Color::new(0.13, 0.15, 0.20, 1.0);

pub fn with_alpha(c: Color, a: f32) -> Color {
    Color::new(c.r, c.g, c.b, a)
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::new(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

/// Fontes do Windows (Segoe UI) se existirem; senão a fonte padrão do macroquad.
pub struct Ui {
    regular: Option<Font>,
    bold: Option<Font>,
}

impl Ui {
    pub async fn new() -> Self {
        let regular = load_ttf_font("C:/Windows/Fonts/segoeui.ttf").await.ok();
        let bold = match load_ttf_font("C:/Windows/Fonts/segoeuib.ttf").await {
            Ok(f) => Some(f),
            Err(_) => regular.clone(),
        };
        Ui { regular, bold }
    }

    fn font(&self, bold: bool) -> Option<&Font> {
        if bold {
            self.bold.as_ref()
        } else {
            self.regular.as_ref()
        }
    }

    /// `y` é a linha de base do texto.
    pub fn text(&self, s: &str, x: f32, y: f32, size: f32, color: Color) {
        self.text_ex(s, x, y, size, color, false);
    }

    pub fn bold(&self, s: &str, x: f32, y: f32, size: f32, color: Color) {
        self.text_ex(s, x, y, size, color, true);
    }

    pub fn text_ex(&self, s: &str, x: f32, y: f32, size: f32, color: Color, bold: bool) {
        draw_text_ex(
            s,
            x.round(),
            y.round(),
            TextParams {
                font: self.font(bold),
                font_size: size as u16,
                color,
                ..Default::default()
            },
        );
    }

    pub fn width(&self, s: &str, size: f32, bold: bool) -> f32 {
        measure_text(s, self.font(bold), size as u16, 1.0).width
    }

    pub fn text_right(&self, s: &str, right: f32, y: f32, size: f32, color: Color, bold: bool) {
        let w = self.width(s, size, bold);
        self.text_ex(s, right - w, y, size, color, bold);
    }

    pub fn text_center(&self, s: &str, cx: f32, y: f32, size: f32, color: Color, bold: bool) {
        let w = self.width(s, size, bold);
        self.text_ex(s, cx - w / 2.0, y, size, color, bold);
    }

    /// Painel com título. Devolve o y onde o conteúdo começa.
    pub fn panel(&self, r: Rect, title: &str) -> f32 {
        draw_rectangle(r.x, r.y, r.w, r.h, PANEL_BG);
        draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.0, BORDER);
        draw_rectangle(r.x, r.y, 3.0, r.h, with_alpha(ACCENT, 0.85));
        if title.is_empty() {
            return r.y + 14.0;
        }
        self.bold(title, r.x + 16.0, r.y + 24.0, 14.0, ACCENT);
        r.y + 36.0
    }

    /// Linha "chave ........ valor".
    pub fn row(&self, x: f32, w: f32, y: f32, key: &str, value: &str, value_color: Color) {
        self.text(key, x, y, 16.0, MUTED);
        self.text_right(value, x + w, y, 16.0, value_color, true);
    }

    pub fn separator(&self, x: f32, w: f32, y: f32) {
        draw_line(x, y, x + w, y, 1.0, BORDER);
    }

    /// Barra de progresso fina.
    pub fn bar(&self, x: f32, y: f32, w: f32, h: f32, frac: f32, color: Color) {
        draw_rectangle(x, y, w, h, Color::new(1.0, 1.0, 1.0, 0.08));
        draw_rectangle(x, y, w * frac.clamp(0.0, 1.0), h, color);
    }

    /// Etiqueta colorida (ex.: TREINANDO / PAUSADO).
    pub fn chip(&self, label: &str, right: f32, y: f32, color: Color) {
        let w = self.width(label, 13.0, true) + 16.0;
        draw_rectangle(right - w, y, w, 22.0, with_alpha(color, 0.18));
        draw_rectangle_lines(right - w, y, w, 22.0, 1.0, with_alpha(color, 0.7));
        self.bold(label, right - w + 8.0, y + 16.0, 13.0, color);
    }
}

fn dashed_hline(x0: f32, x1: f32, y: f32, color: Color) {
    let mut x = x0;
    while x < x1 {
        draw_line(x, y, (x + 6.0).min(x1), y, 1.5, color);
        x += 10.0;
    }
}

pub struct Series<'a> {
    pub label: &'a str,
    pub values: &'a [f32],
    pub color: Color,
    pub width: f32,
    /// Mostra o último valor na ponta da linha.
    pub tag: bool,
}

pub enum Scale {
    /// Escala log (bom para erro em px, que cai de 300 para 10).
    Log,
    Linear { min: f32, max: f32, ticks: &'static [f32] },
}

/// Gráfico de linhas dentro de um painel.
pub fn chart(
    ui: &Ui,
    r: Rect,
    title: &str,
    series: &[Series],
    scale: Scale,
    unit: &str,
    reference: Option<(f32, &str)>,
) {
    let top = ui.panel(r, title);

    // Legenda
    let mut lx = r.x + 16.0;
    let ly = top + 4.0;
    for s in series {
        if s.label.is_empty() {
            continue;
        }
        draw_rectangle(lx, ly - 9.0, 14.0, 3.0, s.color);
        ui.text(s.label, lx + 20.0, ly, 14.0, MUTED);
        lx += 20.0 + ui.width(s.label, 14.0, false) + 16.0;
    }

    let plot = Rect::new(r.x + 50.0, top + 16.0, r.w - 66.0, r.h - (top - r.y) - 40.0);
    let n = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if n < 2 {
        ui.text_center(
            "aguardando as primeiras gerações...",
            plot.x + plot.w / 2.0,
            plot.y + plot.h / 2.0,
            15.0,
            MUTED,
            false,
        );
        return;
    }

    // Faixa do eixo y
    let all = series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .filter(|v| v.is_finite());
    let (mut lo, mut hi) = match scale {
        Scale::Log => {
            let (mn, mx) = all.fold((f32::MAX, 0.0f32), |(a, b), v| (a.min(v.max(0.5)), b.max(v)));
            let lo = (mn * 0.8).max(1.0);
            (lo, (mx * 1.25).max(lo * 4.0))
        }
        Scale::Linear { min, max, .. } => (min, max),
    };
    if let (Scale::Log, Some((rv, _))) = (&scale, reference) {
        lo = lo.min(rv * 0.7);
        hi = hi.max(rv * 1.5);
    }
    let y_of = |v: f32| -> f32 {
        let t = match scale {
            Scale::Log => (v.max(lo).ln() - lo.ln()) / (hi.ln() - lo.ln()),
            Scale::Linear { .. } => (v - lo) / (hi - lo),
        };
        plot.y + plot.h - t.clamp(0.0, 1.0) * plot.h
    };
    let x_of = |i: usize| plot.x + i as f32 / (n - 1) as f32 * plot.w;

    // Grade + rótulos do eixo y
    let log_ticks = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0];
    let ticks: &[f32] = match scale {
        Scale::Log => &log_ticks,
        Scale::Linear { ticks, .. } => ticks,
    };
    for &t in ticks.iter().filter(|&&t| t >= lo && t <= hi) {
        let y = y_of(t);
        draw_line(plot.x, y, plot.x + plot.w, y, 1.0, GRID);
        ui.text_right(&format!("{t}"), plot.x - 8.0, y + 5.0, 13.0, MUTED, false);
    }
    // Eixo x: ~5 marcas de geração
    let step = ((n - 1) as f32 / 4.0).ceil().max(1.0) as usize;
    let mut i = 0;
    while i < n {
        let x = x_of(i);
        draw_line(x, plot.y + plot.h, x, plot.y + plot.h + 4.0, 1.0, MUTED);
        ui.text_center(&format!("{i}"), x, plot.y + plot.h + 18.0, 13.0, MUTED, false);
        i += step;
    }
    draw_rectangle_lines(plot.x, plot.y, plot.w, plot.h, 1.0, BORDER);

    if let Some((rv, label)) = reference {
        let y = y_of(rv);
        dashed_hline(plot.x, plot.x + plot.w, y, with_alpha(RED, 0.75));
        ui.text(label, plot.x + 6.0, y - 5.0, 12.0, with_alpha(RED, 0.9));
    }

    for s in series {
        let pts: Vec<Vec2> = s
            .values
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_finite())
            .map(|(i, &v)| vec2(x_of(i), y_of(v)))
            .collect();
        for w in pts.windows(2) {
            draw_line(w[0].x, w[0].y, w[1].x, w[1].y, s.width, s.color);
        }
        if let (true, Some(&last), Some(&v)) = (s.tag, pts.last(), s.values.last()) {
            draw_circle(last.x, last.y, 4.0, s.color);
            let label = format!("{v:.1}{unit}");
            let w = ui.width(&label, 13.0, true) + 10.0;
            let bx = (last.x - w - 8.0).max(plot.x + 2.0);
            draw_rectangle(bx, last.y - 22.0, w, 18.0, with_alpha(PANEL_BG, 0.95));
            ui.bold(&label, bx + 5.0, last.y - 8.0, 13.0, s.color);
        }
    }
}

/// Desenha a rede: arestas coloridas pelo sinal do peso (azul +, laranja −),
/// nós coloridos pela ativação atual.
pub fn draw_network(
    ui: &Ui,
    nn: &NeuralNetwork,
    r: Rect,
    title: &str,
    in_labels: &[String],
    out_labels: &[String],
    out_color: Color,
) {
    let top = ui.panel(r, title);
    let area = Rect::new(r.x + 92.0, top + 6.0, r.w - 92.0 - 112.0, r.h - (top - r.y) - 16.0);

    // Valores por coluna: entradas + saída de cada camada
    let mut columns: Vec<Vec<f64>> = vec![nn.inputs.clone()];
    for layer in &nn.layers {
        columns.push(layer.neurons.iter().map(|n| n.output).collect());
    }
    let n_cols = columns.len();
    let max_nodes = columns.iter().map(|c| c.len()).max().unwrap_or(1) as f32;
    let spacing = (area.h / max_nodes).min(34.0);
    let radius = (spacing * 0.36).clamp(3.5, 9.0);
    let label_size = (spacing * 0.95).clamp(10.0, 14.0);

    let pos: Vec<Vec<Vec2>> = columns
        .iter()
        .enumerate()
        .map(|(j, col)| {
            let x = area.x + j as f32 / (n_cols - 1).max(1) as f32 * area.w;
            let total = (col.len() as f32 - 1.0) * spacing;
            let y0 = area.y + area.h / 2.0 - total / 2.0;
            (0..col.len()).map(|k| vec2(x, y0 + k as f32 * spacing)).collect()
        })
        .collect();

    // Arestas
    for (li, layer) in nn.layers.iter().enumerate() {
        for (ni, neuron) in layer.neurons.iter().enumerate() {
            let to = pos[li + 1][ni];
            for (wi, &w) in neuron.weights.iter().enumerate() {
                let from = pos[li][wi];
                let base = if w >= 0.0 { ACCENT } else { ORANGE };
                let a = 0.05 + 0.5 * (w.abs() as f32 / 2.0).min(1.0);
                draw_line(from.x, from.y, to.x, to.y, 1.2, with_alpha(base, a));
            }
        }
    }

    // Nós
    for (j, col) in columns.iter().enumerate() {
        for (k, &v) in col.iter().enumerate() {
            let p = pos[j][k];
            let target = if v >= 0.0 { ACCENT } else { ORANGE };
            let fill = lerp_color(NODE_DARK, target, (v.abs() as f32).tanh());
            draw_circle(p.x, p.y, radius, fill);
            draw_circle_lines(p.x, p.y, radius, 1.2, with_alpha(WHITE, 0.35));
        }
    }

    for (k, label) in in_labels.iter().enumerate().take(pos[0].len()) {
        let p = pos[0][k];
        ui.text_right(label, p.x - radius - 6.0, p.y + label_size * 0.35, label_size, TEXT, false);
    }
    let last = &pos[n_cols - 1];
    for (k, label) in out_labels.iter().enumerate().take(last.len()) {
        let p = last[k];
        ui.bold(label, p.x + radius + 8.0, p.y + 5.0, 14.0, out_color);
    }
}
