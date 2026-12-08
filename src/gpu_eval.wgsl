// Avaliação em massa na GPU: uma thread = (rede, cenário).
// Faz o forward da MLP (2 camadas ocultas ReLU + saída tanh), decodifica ângulo/força,
// simula o tiro com colisão e mede a menor distância ao alvo e o tempo de voo.
// Espelha src/sim.rs (trajectory + closest) e src/eval.rs (policy).

struct Params {
    pop: u32,
    scen: u32,
    n_in: u32,
    h1: u32,
    h2: u32,
    n_out: u32,
    n_params: u32,
    row: u32,          // threads por linha do dispatch 2D
    time_weight: f32,
    _p0: f32,
    _p1: f32,
    _p2: f32,
};

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> weights: array<f32>;  // pop * n_params
@group(0) @binding(2) var<storage, read> inputs: array<f32>;   // scen * 12 (sim::encode)
@group(0) @binding(3) var<storage, read> scenes: array<f32>;   // scen * 12: tx ty nobs _ | x0 x1 y0 y1 | x0 x1 y0 y1
@group(0) @binding(4) var<storage, read_write> result: array<f32>; // pop * scen * 2: dist, cost

const GROUND_Y: f32 = 985.0;
const WORLD_W: f32 = 3840.0;
const GRAVITY: f32 = 200.0;
const PIVOT_X: f32 = 312.0;
const PIVOT_Y: f32 = 960.0;
const MUZZLE: f32 = 70.0;
const DT: f32 = 0.066;
const MAX_STEPS: u32 = 240u;
const MIN_F: f32 = 700.0;
const MAX_F: f32 = 900.0;
const MAX_ROT: f32 = 1.5;
const CLIP: f32 = 600.0;
const NO_HIT: f32 = 2.0;

// Entrada do segmento a->b no retângulo (Liang–Barsky). NO_HIT se não cruza.
fn rect_hit(a: vec2<f32>, b: vec2<f32>, r: vec4<f32>) -> f32 {
    let d = b - a;
    var u0 = 0.0;
    var u1 = 1.0;
    let ps = array<f32, 4>(-d.x, d.x, -d.y, d.y);
    let qs = array<f32, 4>(a.x - r.x, r.y - a.x, a.y - r.z, r.w - a.y);
    for (var k = 0u; k < 4u; k++) {
        let p = ps[k];
        let q = qs[k];
        if (p == 0.0) {
            if (q < 0.0) { return NO_HIT; }
        } else {
            let t = q / p;
            if (p < 0.0) { u0 = max(u0, t); } else { u1 = min(u1, t); }
            if (u0 > u1) { return NO_HIT; }
        }
    }
    return u0;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x + gid.y * P.row;
    if (idx >= P.pop * P.scen) { return; }
    let ind = idx / P.scen;
    let s = idx % P.scen;

    // ---------- forward ----------
    var h1v: array<f32, 64>;
    var h2v: array<f32, 64>;
    var w = ind * P.n_params;
    let ib = s * 12u;
    for (var n = 0u; n < P.h1; n++) {
        var z = 0.0;
        for (var i = 0u; i < P.n_in; i++) { z += weights[w + i] * inputs[ib + i]; }
        z += weights[w + P.n_in];
        h1v[n] = max(z, 0.0);
        w += P.n_in + 1u;
    }
    for (var n = 0u; n < P.h2; n++) {
        var z = 0.0;
        for (var i = 0u; i < P.h1; i++) { z += weights[w + i] * h1v[i]; }
        z += weights[w + P.h1];
        h2v[n] = max(z, 0.0);
        w += P.h1 + 1u;
    }
    var o = vec2<f32>(0.0, 0.0);
    for (var n = 0u; n < 2u; n++) {
        var z = 0.0;
        for (var i = 0u; i < P.h2; i++) { z += weights[w + i] * h2v[i]; }
        z += weights[w + P.h2];
        o[n] = tanh(z);
        w += P.h2 + 1u;
    }
    let angle = clamp(o.x, -1.0, 1.0) * MAX_ROT;
    let force = MIN_F + (clamp(o.y, -1.0, 1.0) + 1.0) * 0.5 * (MAX_F - MIN_F);

    // ---------- cenário ----------
    let sb = s * 12u;
    let tgt = vec2<f32>(scenes[sb], scenes[sb + 1u]);
    let nobs = u32(scenes[sb + 2u]);
    let r0 = vec4<f32>(scenes[sb + 4u], scenes[sb + 5u], scenes[sb + 6u], scenes[sb + 7u]);
    let r1 = vec4<f32>(scenes[sb + 8u], scenes[sb + 9u], scenes[sb + 10u], scenes[sb + 11u]);

    // ---------- trajetória + menor distância ----------
    let p0 = vec2<f32>(PIVOT_X + MUZZLE * sin(angle), PIVOT_Y - MUZZLE * cos(angle));
    let v = vec2<f32>(force * sin(angle), -force * cos(angle));
    var prev = p0;
    var best = 1e9;
    var best_t = 0.0;
    for (var k = 1u; k <= MAX_STEPS; k++) {
        let t = f32(k) * DT;
        let p = vec2<f32>(p0.x + v.x * t, p0.y + v.y * t + 0.5 * GRAVITY * t * t);
        var u = NO_HIT;
        if (nobs > 0u) { u = min(u, rect_hit(prev, p, r0)); }
        if (nobs > 1u) { u = min(u, rect_hit(prev, p, r1)); }
        var end = p;
        var done = false;
        if (u <= 1.0) {
            end = prev + (p - prev) * u;
            done = true;
        } else if (p.y >= GROUND_Y) {
            end = prev + (p - prev) * ((GROUND_Y - prev.y) / (p.y - prev.y));
            done = true;
        }
        // distância do alvo ao segmento prev -> end
        let d = end - prev;
        let len2 = dot(d, d);
        var us = 0.0;
        if (len2 > 0.0) { us = clamp(dot(tgt - prev, d) / len2, 0.0, 1.0); }
        let dist = length(prev + d * us - tgt);
        if (dist < best) {
            best = dist;
            best_t = (f32(k - 1u) + us) * DT;
        }
        if (done || p.x < -200.0 || p.x > WORLD_W + 200.0) { break; }
        prev = p;
    }

    let ob = idx * 2u;
    result[ob] = best;
    result[ob + 1u] = min(best, CLIP) + P.time_weight * best_t;
}

// Segundo passo: uma thread por rede soma os resultados de todos os cenários.
// sums[i*4 + 0..3] = (erro cortado, custo, acertos, _)
@group(0) @binding(5) var<storage, read_write> sums: array<f32>;
const HIT: f32 = 25.0;

@compute @workgroup_size(64)
fn reduce(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x + gid.y * P.row;
    if (i >= P.pop) { return; }
    var e = 0.0;
    var c = 0.0;
    var h = 0.0;
    let base = i * P.scen * 2u;
    for (var s = 0u; s < P.scen; s++) {
        let d = result[base + s * 2u];
        e += min(d, CLIP);
        c += result[base + s * 2u + 1u];
        if (d <= HIT) { h += 1.0; }
    }
    let n = f32(P.scen);
    sums[i * 4u] = e / n;
    sums[i * 4u + 1u] = c / n;
    sums[i * 4u + 2u] = h / n;
    sums[i * 4u + 3u] = 0.0;
}
