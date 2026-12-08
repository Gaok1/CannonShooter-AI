// Reprodução na GPU: uma thread por (filho, peso).
// dst[filho] = src[pai do filho] + mutação gaussiana (exceto na elite, que é copiada igual).
// Os pais (elite + torneio) são escolhidos na CPU, que só precisa das notas.

struct Breed {
    pop: u32,
    n_params: u32,
    elite: u32,
    row: u32,
    seed: u32,
    rate: f32,   // fração dos pesos mutados
    sigma: f32,  // temperatura
    _p: f32,
};

@group(0) @binding(0) var<uniform> B: Breed;
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;
@group(0) @binding(3) var<storage, read> parents: array<u32>;

// Hash PCG: número pseudoaleatório independente por (semente, índice).
fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn unit(h: u32) -> f32 {
    return f32(h >> 8u) / 16777216.0; // [0, 1)
}

@compute @workgroup_size(64)
fn breed(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x + gid.y * B.row;
    if (idx >= B.pop * B.n_params) { return; }
    let child = idx / B.n_params;
    let j = idx % B.n_params;
    var w = src[parents[child] * B.n_params + j];
    if (child >= B.elite) {
        let h = pcg(idx ^ pcg(B.seed));
        if (unit(h) < B.rate) {
            let u1 = max(unit(pcg(h ^ 0x9e3779b9u)), 1e-7);
            let u2 = unit(pcg(h ^ 0x85ebca6bu));
            w += B.sigma * sqrt(-2.0 * log(u1)) * cos(6.2831853 * u2);
        }
    }
    dst[idx] = w;
}
