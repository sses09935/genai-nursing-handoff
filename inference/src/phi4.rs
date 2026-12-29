//! CPU decoder for the checksum-pinned Microsoft Phi-4-mini-instruct GGUF.
//! Only the original short context is supported. The GGUF declares 96 rotary
//! coordinates per 128-dimensional head, tied input/output, and an attention
//! multiplier for LongRoPE. This is deliberately not a generic model loader.
use candle_core::{
    quantized::{
        gguf_file::{Content, TensorInfo},
        QMatMul,
    },
    Device, IndexOp, Module, Result, Shape, Tensor, D,
};
use candle_nn::{kv_cache::KvCache, RmsNorm};
use candle_transformers::utils::{build_additive_causal_mask, repeat_kv};
use std::fs::File;

const H: usize = 24;
const KV: usize = 8;
const D_HEAD: usize = 128;
const ROT: usize = 96;
const WIDTH: usize = H * D_HEAD;
const FF: usize = 8192;
pub const LIMIT: usize = 1024;
const LAYERS: usize = 32;
const VOCAB: usize = 200064;

struct Layer {
    qkv: QMatMul,
    projection: QMatMul,
    gate_up: QMatMul,
    down: QMatMul,
    before_attn: RmsNorm,
    before_ffn: RmsNorm,
    kv: KvCache,
}

struct Angles {
    cos: Tensor,
    sin: Tensor,
}
impl Angles {
    fn new(start: usize, n: usize, factor: f32) -> Result<Self> {
        let mut a = Vec::with_capacity(n * ROT / 2);
        for t in start..start + n {
            for j in (0..ROT).step_by(2) {
                a.push(t as f32 * 10000f32.powf(-(j as f32) / ROT as f32));
            }
        }
        let angle = Tensor::from_vec(a, (n, ROT / 2), &Device::Cpu)?;
        Ok(Self {
            cos: (angle.cos()? * factor as f64)?,
            sin: (angle.sin()? * factor as f64)?,
        })
    }
    fn positions(&self, t: &Tensor) -> Result<Tensor> {
        let part = t.narrow(D::Minus1, 0, ROT)?.contiguous()?;
        let rest = t.narrow(D::Minus1, ROT, D_HEAD - ROT)?;
        let first = candle_nn::rotary_emb::rope(&part, &self.cos, &self.sin)?;
        Tensor::cat(&[first, rest], D::Minus1)?.contiguous()
    }
}
impl Layer {
    fn apply(&mut self, hidden: &Tensor, angles: &Angles, mask: Option<&Tensor>) -> Result<Tensor> {
        let n = hidden.dim(1)?;
        let full = self.qkv.forward(&self.before_attn.forward(hidden)?)?;
        let group = |start, heads| {
            full.narrow(D::Minus1, start, heads * D_HEAD)?
                .reshape((1, n, heads, D_HEAD))?
                .transpose(1, 2)
        };
        let q = angles.positions(&group(0, H)?)?;
        let k = angles.positions(&group(WIDTH, KV)?)?;
        let v = group(WIDTH + KV * D_HEAD, KV)?.contiguous()?;
        let (past_k, past_v) = self.kv.append(&k, &v)?;
        let keys = repeat_kv(past_k, H / KV)?;
        let vals = repeat_kv(past_v, H / KV)?;
        let scaled = (q.matmul(&keys.t()?)? / (D_HEAD as f64).sqrt())?;
        let logits = match mask {
            Some(m) => scaled.broadcast_add(m)?,
            None => scaled,
        };
        let attn = candle_nn::ops::softmax_last_dim(&logits)?
            .matmul(&vals)?
            .transpose(1, 2)?
            .reshape((1, n, WIDTH))?;
        let after = (hidden + self.projection.forward(&attn)?)?;
        let ff = self.gate_up.forward(&self.before_ffn.forward(&after)?)?;
        let fused = (ff.narrow(D::Minus1, 0, FF)?.silu()? * ff.narrow(D::Minus1, FF, FF)?)?;
        after + self.down.forward(&fused)?
    }
}

pub struct Decoder {
    layers: Vec<Layer>,
    norm: RmsNorm,
    classifier: QMatMul,
    row: TensorInfo,
    data: u64,
    row_bytes: u64,
    factor: f32,
    offset: usize,
}
impl Decoder {
    pub fn open(mut source: Content, file: &mut File) -> Result<Self> {
        let field = |name: &str| {
            source
                .metadata
                .get(name)
                .ok_or_else(|| candle_core::Error::Msg(format!("metadata {name}")))
        };
        for (key, want) in [
            ("embedding_length", WIDTH),
            ("block_count", LAYERS),
            ("feed_forward_length", FF),
            ("attention.head_count", H),
            ("attention.head_count_kv", KV),
            ("rope.dimension_count", ROT),
            ("rope.scaling.original_context_length", 4096),
        ] {
            if field(&format!("phi3.{key}"))?.to_u32()? as usize != want {
                candle_core::bail!("unexpected Phi tensor setup: {key}")
            }
        }
        let factor = field("phi3.rope.scaling.attn_factor")?.to_f32()?;
        let eps = field("phi3.attention.layer_norm_rms_epsilon")?.to_f32()? as f64;
        let base = field("phi3.rope.freq_base")?.to_f32()?;
        if base != 10000. || !(1.18..=1.20).contains(&factor) {
            candle_core::bail!("unexpected Phi position setup")
        }
        let device = Device::Cpu;
        let matrix = |reader: &mut File, key: &str| {
            QMatMul::from_qtensor(source.tensor(reader, key, &device)?)
        };
        let norm = |reader: &mut File, key: &str| -> Result<_> {
            let vector = source.tensor(reader, key, &device)?.dequantize(&device)?;
            Ok(RmsNorm::new(vector, eps))
        };
        let classifier = matrix(file, "token_embd.weight")?;
        let output_norm = norm(file, "output_norm.weight")?;
        let mut layers = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let name = |component: &str| format!("blk.{i}.{component}.weight");
            layers.push(Layer {
                qkv: matrix(file, &name("attn_qkv"))?,
                projection: matrix(file, &name("attn_output"))?,
                gate_up: matrix(file, &name("ffn_up"))?,
                down: matrix(file, &name("ffn_down"))?,
                before_attn: norm(file, &name("attn_norm"))?,
                before_ffn: norm(file, &name("ffn_norm"))?,
                kv: KvCache::new(2, LIMIT),
            })
        }
        let table = source
            .tensor_infos
            .remove("token_embd.weight")
            .ok_or_else(|| candle_core::Error::Msg("missing embedding".into()))?;
        if table.shape.dims() != [VOCAB, WIDTH]
            || !WIDTH.is_multiple_of(table.ggml_dtype.block_size())
        {
            candle_core::bail!("incompatible embedding dimensions")
        }
        let row_bytes =
            (WIDTH / table.ggml_dtype.block_size() * table.ggml_dtype.type_size()) as u64;
        Ok(Self {
            layers,
            norm: output_norm,
            classifier,
            row: table,
            data: source.tensor_data_offset,
            row_bytes,
            factor,
            offset: 0,
        })
    }
    pub fn next(&mut self, file: &mut File, ids: &[u32]) -> Result<Tensor> {
        let n = ids.len();
        if n == 0 || n > LIMIT - self.offset || ids.iter().any(|&t| t as usize >= VOCAB) {
            candle_core::bail!("invalid short-context token sequence")
        }
        // Materialise the needed rows, never a full f32 copy of the vocabulary.
        let mut input = Vec::with_capacity(n);
        for &id in ids {
            let part = TensorInfo {
                ggml_dtype: self.row.ggml_dtype,
                shape: Shape::from_dims(&[1, WIDTH]),
                offset: self.row.offset + u64::from(id) * self.row_bytes,
            };
            input.push(
                part.read(file, self.data, &Device::Cpu)?
                    .dequantize(&Device::Cpu)?,
            );
        }
        let mut x = Tensor::cat(&input, 0)?.unsqueeze(0)?;
        let positions = Angles::new(self.offset, n, self.factor)?;
        let mask = if n > 1 {
            Some(build_additive_causal_mask(
                n,
                self.offset,
                None,
                &Device::Cpu,
                x.dtype(),
            )?)
        } else {
            None
        };
        for layer in &mut self.layers {
            x = layer.apply(&x, &positions, mask.as_ref())?;
        }
        self.offset += n;
        let last = x.i((.., n - 1, ..))?.contiguous()?;
        self.classifier.forward(&self.norm.forward(&last)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_positions_leave_last_quarter_unchanged() -> Result<()> {
        let a = Angles::new(0, 2, 1.1902381)?;
        let x = Tensor::ones((1, 1, 2, D_HEAD), candle_core::DType::F32, &Device::Cpu)?;
        let y = a.positions(&x)?.flatten_all()?.to_vec1::<f32>()?;
        assert_eq!(y.len(), 2 * D_HEAD);
        for i in 0..2 {
            assert!(y[i * D_HEAD + ROT..(i + 1) * D_HEAD]
                .iter()
                .all(|v| *v == 1.0));
        }
        assert!((y[0] - 1.1902381).abs() < 1.0e-5);
        assert!((y[D_HEAD] - 1.1902381 * (1.0f32.cos() - 1.0f32.sin())).abs() < 1.0e-5);
        Ok(())
    }
}
