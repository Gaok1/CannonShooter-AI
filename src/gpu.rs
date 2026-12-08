//! Algoritmo genético na GPU (wgpu: Vulkan / DirectX 12). A população mora na placa:
//!   1. `main` (gpu_eval.wgsl): uma thread por (rede, cenário) faz o forward e simula o tiro;
//!   2. `reduce`: uma thread por rede soma os cenários (só 4 números por rede voltam à CPU);
//!   3. `breed` (gpu_breed.wgsl): uma thread por (filho, peso) copia o pai e aplica a mutação.
//! A CPU só escolhe os pais (elite + torneio) a partir das notas, e baixa o campeão.

use crate::neural_network::neural_network_f::NeuralNetwork;
use crate::sim::{self, Scenario};
use rayon::prelude::*;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    pop: u32,
    scen: u32,
    n_in: u32,
    h1: u32,
    h2: u32,
    n_out: u32,
    n_params: u32,
    row: u32,
    time_weight: f32,
    _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BreedParams {
    pop: u32,
    n_params: u32,
    elite: u32,
    row: u32,
    seed: u32,
    rate: f32,
    sigma: f32,
    _p: f32,
}

const WG: u32 = 64;
const MAX_GROUPS_X: u32 = 65_535;
/// Tamanho máximo das camadas ocultas aceito pelo shader.
pub const MAX_HIDDEN: usize = 64;

/// Saída por rede: erro médio (cortado), custo médio (erro + penalidade de tempo), taxa de acerto.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fitness {
    pub err: f64,
    pub cost: f64,
    pub hit: f64,
}

/// Buffers da população: pesos em dois buffers que se alternam a cada geração.
struct PopBufs {
    pop: usize,
    n_params: usize,
    h1: usize,
    h2: usize,
    weights: [wgpu::Buffer; 2],
    cur: usize,
    parents: wgpu::Buffer,
    breed_params: wgpu::Buffer,
    champ_readback: wgpu::Buffer,
    breed_bind: [wgpu::BindGroup; 2], // [k]: lê weights[k], escreve weights[1-k]
}

/// Buffers dos cenários e resultados (dependem do tamanho da população e do lote).
struct ScenBufs {
    scen: usize,
    params_eval: wgpu::Buffer,
    params_reduce: wgpu::Buffer,
    inputs: wgpu::Buffer,
    scenes: wgpu::Buffer,
    sums: wgpu::Buffer,
    readback: wgpu::Buffer,
    eval_bind: [wgpu::BindGroup; 2], // [k]: avalia weights[k]
    reduce_bind: wgpu::BindGroup,
    _result: wgpu::Buffer,
}

pub struct GpuEval {
    device: wgpu::Device,
    queue: wgpu::Queue,
    eval: wgpu::ComputePipeline,
    reduce: wgpu::ComputePipeline,
    breed: wgpu::ComputePipeline,
    pub adapter_name: String,
    popb: Option<PopBufs>,
    scenb: Option<ScenBufs>,
}

/// Pesos achatados na ordem de all_weights_mut (camada -> neurônio -> pesos, bias).
fn flatten(nn: &NeuralNetwork, out: &mut [f32]) {
    let mut k = 0;
    for layer in &nn.layers {
        for n in &layer.neurons {
            for &w in &n.weights {
                out[k] = w as f32;
                k += 1;
            }
            out[k] = n.bias as f32;
            k += 1;
        }
    }
}

fn grid(threads: u32) -> (u32, u32, u32) {
    let groups = threads.div_ceil(WG).max(1);
    let gx = groups.min(MAX_GROUPS_X);
    (gx, groups.div_ceil(gx), gx * WG)
}

fn entry(binding: u32, buf: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: buf.as_entire_binding() }
}

impl GpuEval {
    /// None se não houver GPU utilizável (ou os shaders não compilarem nela).
    pub fn new() -> Option<Self> {
        pollster::block_on(Self::init())
    }

    async fn init() -> Option<Self> {
        // Só Vulkan/DX12: o backend OpenGL da wgpu criaria um contexto GL próprio e
        // roubaria o contexto do macroquad (a janela do jogo).
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(desc);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .ok()?;
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("cannon-ga"),
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .ok()?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = |label: &str, src: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            })
        };
        let m_eval = module("gpu_eval.wgsl", include_str!("gpu_eval.wgsl"));
        let m_breed = module("gpu_breed.wgsl", include_str!("gpu_breed.wgsl"));
        for m in [&m_eval, &m_breed] {
            for msg in &m.get_compilation_info().await.messages {
                eprintln!("shader: {:?} {} {:?}", msg.message_type, msg.message, msg.location);
            }
        }
        let pipe = |m: &wgpu::ShaderModule, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: m,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (eval, reduce, breed) = (pipe(&m_eval, "main"), pipe(&m_eval, "reduce"), pipe(&m_breed, "breed"));
        if scope.pop().await.is_some() {
            eprintln!("GPU: shader inválido, usando a CPU");
            return None;
        }
        Some(GpuEval {
            device,
            queue,
            eval,
            reduce,
            breed,
            adapter_name: format!("{} ({:?})", info.name, info.backend),
            popb: None,
            scenb: None,
        })
    }

    fn buffer(&self, label: &str, size: usize, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size.max(16) as u64,
            usage,
            mapped_at_creation: false,
        })
    }

    /// Manda a população para a GPU (ela passa a morar lá).
    pub fn upload_population(&mut self, pop: &[NeuralNetwork]) {
        use wgpu::BufferUsages as U;
        let nn0 = &pop[0];
        assert_eq!(nn0.layers.len(), 3, "GPU: precisa de 2 camadas ocultas");
        let (h1, h2) = (nn0.layers[0].neurons.len(), nn0.layers[1].neurons.len());
        assert!(h1 <= MAX_HIDDEN && h2 <= MAX_HIDDEN, "GPU: camadas ocultas de no máximo {MAX_HIDDEN}");
        let n_params = crate::grad::n_params(nn0);
        let np = pop.len();

        let same = matches!(&self.popb, Some(p) if p.pop == np && p.n_params == n_params);
        if !same {
            let wsize = np * n_params * 4;
            let weights = [
                self.buffer("weights_a", wsize, U::STORAGE | U::COPY_DST | U::COPY_SRC),
                self.buffer("weights_b", wsize, U::STORAGE | U::COPY_DST | U::COPY_SRC),
            ];
            let parents = self.buffer("parents", np * 4, U::STORAGE | U::COPY_DST);
            let breed_params = self.buffer("breed_params", std::mem::size_of::<BreedParams>(), U::UNIFORM | U::COPY_DST);
            let champ_readback = self.buffer("champion", n_params * 4, U::MAP_READ | U::COPY_DST);
            let layout = self.breed.get_bind_group_layout(0);
            let bind = |s: usize, d: usize| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("breed"),
                    layout: &layout,
                    entries: &[entry(0, &breed_params), entry(1, &weights[s]), entry(2, &weights[d]), entry(3, &parents)],
                })
            };
            let breed_bind = [bind(0, 1), bind(1, 0)];
            self.popb = Some(PopBufs { pop: np, n_params, h1, h2, weights, cur: 0, parents, breed_params, champ_readback, breed_bind });
            self.scenb = None; // os bind groups de avaliação apontam para os pesos antigos
        }
        let mut w = vec![0.0f32; np * n_params];
        w.par_chunks_mut(n_params).zip(pop.par_iter()).for_each(|(dst, nn)| flatten(nn, dst));
        let p = self.popb.as_mut().unwrap();
        p.cur = 0;
        self.queue.write_buffer(&p.weights[0], 0, bytemuck::cast_slice(&w));
    }

    fn ensure_scen(&mut self, scen: usize) {
        if matches!(&self.scenb, Some(s) if s.scen == scen) {
            return;
        }
        use wgpu::BufferUsages as U;
        let np = self.popb.as_ref().expect("upload_population antes").pop;
        let psize = std::mem::size_of::<Params>();
        let params_eval = self.buffer("params_eval", psize, U::UNIFORM | U::COPY_DST);
        let params_reduce = self.buffer("params_reduce", psize, U::UNIFORM | U::COPY_DST);
        let inputs = self.buffer("inputs", scen * 12 * 4, U::STORAGE | U::COPY_DST);
        let scenes = self.buffer("scenes", scen * 12 * 4, U::STORAGE | U::COPY_DST);
        let result = self.buffer("result", np * scen * 2 * 4, U::STORAGE);
        let sums = self.buffer("sums", np * 4 * 4, U::STORAGE | U::COPY_SRC);
        let readback = self.buffer("readback", np * 4 * 4, U::MAP_READ | U::COPY_DST);
        let p = self.popb.as_ref().unwrap();
        let layout = self.eval.get_bind_group_layout(0);
        let eval_bind = [0, 1].map(|k| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("eval"),
                layout: &layout,
                entries: &[entry(0, &params_eval), entry(1, &p.weights[k]), entry(2, &inputs), entry(3, &scenes), entry(4, &result)],
            })
        });
        let reduce_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reduce"),
            layout: &self.reduce.get_bind_group_layout(0),
            entries: &[entry(0, &params_reduce), entry(4, &result), entry(5, &sums)],
        });
        self.scenb = Some(ScenBufs {
            scen,
            params_eval,
            params_reduce,
            inputs,
            scenes,
            sums,
            readback,
            eval_bind,
            reduce_bind,
            _result: result,
        });
    }

    fn read<T: bytemuck::Pod>(&self, buf: &wgpu::Buffer, bytes: u64) -> Vec<T> {
        let slice = buf.slice(..bytes);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("GPU: falha ao ler"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU: poll");
        let out = bytemuck::cast_slice(&slice.get_mapped_range().expect("GPU: map")).to_vec();
        buf.unmap();
        out
    }

    /// Avalia a população residente em todos os cenários (1 tiro por cenário, alvo parado).
    pub fn evaluate_resident(&mut self, scen: &[Scenario], time_weight: f32) -> Vec<Fitness> {
        let ns = scen.len();
        self.ensure_scen(ns);
        let (p, s) = (self.popb.as_ref().unwrap(), self.scenb.as_ref().unwrap());
        let np = p.pop;

        let mut inputs = Vec::with_capacity(ns * 12);
        let mut scenes = Vec::with_capacity(ns * 12);
        for sc in scen {
            inputs.extend(sim::encode(sc.target, &sc.obstacles).iter().map(|&v| v as f32));
            let mut row = [0.0f32; 12];
            row[0] = sc.target.x;
            row[1] = sc.target.y;
            row[2] = sc.obstacles.len().min(2) as f32;
            for (k, o) in sc.obstacles.iter().take(2).enumerate() {
                row[4 + 4 * k..8 + 4 * k].copy_from_slice(&[o.x0, o.x1, o.y0, o.y1]);
            }
            scenes.extend_from_slice(&row);
        }
        let (ex, ey, erow) = grid((np * ns) as u32);
        let (rx, ry, rrow) = grid(np as u32);
        let mut params = Params {
            pop: np as u32,
            scen: ns as u32,
            n_in: sim::N_INPUTS as u32,
            h1: p.h1 as u32,
            h2: p.h2 as u32,
            n_out: 2,
            n_params: p.n_params as u32,
            row: erow,
            time_weight,
            _pad: [0.0; 3],
        };
        self.queue.write_buffer(&s.params_eval, 0, bytemuck::bytes_of(&params));
        params.row = rrow;
        self.queue.write_buffer(&s.params_reduce, 0, bytemuck::bytes_of(&params));
        self.queue.write_buffer(&s.inputs, 0, bytemuck::cast_slice(&inputs));
        self.queue.write_buffer(&s.scenes, 0, bytemuck::cast_slice(&scenes));

        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("eval") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("eval"), timestamp_writes: None });
            pass.set_pipeline(&self.eval);
            pass.set_bind_group(0, &s.eval_bind[p.cur], &[]);
            pass.dispatch_workgroups(ex, ey, 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("reduce"), timestamp_writes: None });
            pass.set_pipeline(&self.reduce);
            pass.set_bind_group(0, &s.reduce_bind, &[]);
            pass.dispatch_workgroups(rx, ry, 1);
        }
        let bytes = (np * 4 * 4) as u64;
        enc.copy_buffer_to_buffer(&s.sums, 0, &s.readback, 0, bytes);
        self.queue.submit([enc.finish()]);

        let out: Vec<f32> = self.read(&s.readback, bytes);
        out.chunks_exact(4).map(|c| Fitness { err: c[0] as f64, cost: c[1] as f64, hit: c[2] as f64 }).collect()
    }

    /// Sobe a população e avalia (usado na conferência contra a CPU).
    pub fn evaluate(&mut self, pop: &[NeuralNetwork], scen: &[Scenario], time_weight: f32) -> Vec<Fitness> {
        self.upload_population(pop);
        self.evaluate_resident(scen, time_weight)
    }

    /// Próxima geração na GPU: o filho i nasce do pai `parents[i]`; os `elite` primeiros
    /// são cópias exatas, os demais recebem mutação gaussiana (fração `rate`, desvio `sigma`).
    pub fn breed(&mut self, parents: &[u32], elite: usize, rate: f64, sigma: f64, seed: u32) {
        let p = self.popb.as_mut().expect("upload_population antes");
        assert_eq!(parents.len(), p.pop);
        let (gx, gy, row) = grid((p.pop * p.n_params) as u32);
        let bp = BreedParams {
            pop: p.pop as u32,
            n_params: p.n_params as u32,
            elite: elite as u32,
            row,
            seed,
            rate: rate as f32,
            sigma: sigma as f32,
            _p: 0.0,
        };
        self.queue.write_buffer(&p.breed_params, 0, bytemuck::bytes_of(&bp));
        self.queue.write_buffer(&p.parents, 0, bytemuck::cast_slice(parents));
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("breed") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("breed"), timestamp_writes: None });
            pass.set_pipeline(&self.breed);
            pass.set_bind_group(0, &p.breed_bind[p.cur], &[]);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        self.queue.submit([enc.finish()]);
        p.cur = 1 - p.cur;
    }

    /// Baixa várias redes da população residente numa ida só, preenchendo cópias de `template`.
    pub fn download_many(&mut self, indices: &[usize], template: &NeuralNetwork) -> Vec<NeuralNetwork> {
        let p = self.popb.as_ref().expect("upload_population antes");
        let nb = p.n_params * 4;
        let rb = self.buffer("download", indices.len() * nb, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("download") });
        for (k, &i) in indices.iter().enumerate() {
            enc.copy_buffer_to_buffer(&p.weights[p.cur], (i * nb) as u64, &rb, (k * nb) as u64, nb as u64);
        }
        self.queue.submit([enc.finish()]);
        let w: Vec<f32> = self.read(&rb, (indices.len() * nb) as u64);
        w.par_chunks(p.n_params)
            .map(|chunk| {
                let mut nn = template.clone();
                for (dst, &v) in nn.all_weights_mut().into_iter().zip(chunk) {
                    *dst = v as f64;
                }
                nn
            })
            .collect()
    }

    /// Baixa os pesos da rede `i` da população residente para dentro de `into`.
    pub fn download(&mut self, i: usize, into: &mut NeuralNetwork) {
        let p = self.popb.as_ref().expect("upload_population antes");
        let bytes = (p.n_params * 4) as u64;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("champion") });
        enc.copy_buffer_to_buffer(&p.weights[p.cur], (i * p.n_params * 4) as u64, &p.champ_readback, 0, bytes);
        self.queue.submit([enc.finish()]);
        let w: Vec<f32> = self.read(&p.champ_readback, bytes);
        for (dst, v) in into.all_weights_mut().into_iter().zip(w) {
            *dst = v as f64;
        }
    }
}
