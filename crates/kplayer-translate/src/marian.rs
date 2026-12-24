//! The Marian translation network: six encoder and six decoder layers, run on the processor.

use candle_core::{D, DType, Device, Result, Tensor};
use candle_nn::{Embedding, LayerNorm, Linear, Module, VarBuilder, embedding, layer_norm, linear, ops::softmax_last_dim};

const WIDTH: usize = 1024;
const INNER: usize = 4096;
const HEADS: usize = 16;
const LAYERS: usize = 6;
pub const VOCABULARY: usize = 58829;
/// Fills short sentences up, and is also what every translation starts from.
pub const PAD: u32 = 58828;

struct Attention {
    query: Linear,
    key: Linear,
    value: Linear,
    out: Linear,
}

/// Keys and values that later steps look back at.
type Memory = (Tensor, Tensor);

impl Attention {
    fn new(vb: VarBuilder) -> Result<Self> {
        let part = |name| linear(WIDTH, WIDTH, vb.pp(name));
        Ok(Self { query: part("q_proj")?, key: part("k_proj")?, value: part("v_proj")?, out: part("out_proj")? })
    }

    fn heads(xs: Tensor) -> Result<Tensor> {
        let (rows, length, _) = xs.dims3()?;
        xs.reshape((rows, length, HEADS, WIDTH / HEADS))?.transpose(1, 2)?.contiguous()
    }

    fn memory(&self, xs: &Tensor) -> Result<Memory> {
        Ok((Self::heads(self.key.forward(xs)?)?, Self::heads(self.value.forward(xs)?)?))
    }

    fn forward(&self, xs: &Tensor, (keys, values): &Memory, mask: Option<&Tensor>) -> Result<Tensor> {
        let scale = ((WIDTH / HEADS) as f64).powf(-0.5);
        let mut weights = (Self::heads(self.query.forward(xs)?)?.matmul(&keys.transpose(2, 3)?)? * scale)?;
        if let Some(mask) = mask {
            weights = weights.broadcast_add(mask)?;
        }
        let (rows, length, _) = xs.dims3()?;
        let seen = softmax_last_dim(&weights)?.matmul(values)?;
        self.out.forward(&seen.transpose(1, 2)?.reshape((rows, length, WIDTH))?)
    }
}

struct Layer {
    own: Attention,
    own_norm: LayerNorm,
    /// Looks at the source text; only the decoder has it.
    other: Option<(Attention, LayerNorm)>,
    grow: Linear,
    shrink: Linear,
    norm: LayerNorm,
}

impl Layer {
    fn new(vb: VarBuilder, decoder: bool) -> Result<Self> {
        let norm = |name| layer_norm(WIDTH, 1e-5, vb.pp(name));
        let other = match decoder {
            true => Some((Attention::new(vb.pp("encoder_attn"))?, norm("encoder_attn_layer_norm")?)),
            false => None,
        };
        Ok(Self {
            own: Attention::new(vb.pp("self_attn"))?,
            own_norm: norm("self_attn_layer_norm")?,
            other,
            grow: linear(WIDTH, INNER, vb.pp("fc1"))?,
            shrink: linear(INNER, WIDTH, vb.pp("fc2"))?,
            norm: norm("final_layer_norm")?,
        })
    }

    fn think(&self, xs: &Tensor) -> Result<Tensor> {
        self.norm.forward(&(self.shrink.forward(&self.grow.forward(xs)?.relu()?)? + xs)?)
    }
}

pub struct Marian {
    words: Embedding,
    encoder: Vec<Layer>,
    decoder: Vec<Layer>,
    bias: Tensor,
}

/// What the decoder has written so far, for several sentences at once.
pub struct State {
    /// For each decoder layer.
    own: Vec<Option<Memory>>,
    source: Vec<Memory>,
    mask: Tensor,
    length: usize,
}

fn pick(memory: &Memory, rows: &Tensor) -> Result<Memory> {
    Ok((memory.0.index_select(rows, 0)?, memory.1.index_select(rows, 0)?))
}

impl State {
    /// Keeps these rows, in this order; a row can be repeated.
    pub fn select(&mut self, rows: &[u32]) -> Result<()> {
        let rows = Tensor::new(rows, &Device::Cpu)?;
        for memory in self.own.iter_mut().flatten().chain(&mut self.source) {
            *memory = pick(memory, &rows)?;
        }
        self.mask = self.mask.index_select(&rows, 0)?;
        Ok(())
    }
}

/// Sines in the first half, cosines in the second.
fn places(from: usize, length: usize) -> Result<Tensor> {
    let half = WIDTH / 2;
    let angle = |p: usize, i: usize| p as f32 / 10000f32.powf(2.0 * i as f32 / WIDTH as f32);
    let values: Vec<f32> = (from..from + length)
        .flat_map(|p| (0..half).map(move |i| angle(p, i).sin()).chain((0..half).map(move |i| angle(p, i).cos())))
        .collect();
    Tensor::from_vec(values, (1, length, WIDTH), &Device::Cpu)
}

impl Marian {
    pub fn load(file: &std::path::Path) -> Result<Self> {
        // SAFETY: the file is only replaced as a whole, by a rename, and never while a model is in use.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[file], DType::F32, &Device::Cpu)? };
        let layers = |name: &str, decoder| {
            (0..LAYERS).map(|i| Layer::new(vb.pp(format!("model.{name}.layers.{i}")), decoder)).collect::<Result<Vec<_>>>()
        };
        Ok(Self {
            words: embedding(VOCABULARY, WIDTH, vb.pp("model.shared"))?,
            encoder: layers("encoder", false)?,
            decoder: layers("decoder", true)?,
            bias: vb.get((1, VOCABULARY), "final_logits_bias")?,
        })
    }

    fn embed(&self, ids: Vec<u32>, rows: usize, from: usize) -> Result<Tensor> {
        let length = ids.len() / rows;
        let words = self.words.forward(&Tensor::from_vec(ids, (rows, length), &Device::Cpu)?)?;
        (words * (WIDTH as f64).sqrt())?.broadcast_add(&places(from, length)?)
    }

    /// Reads the sentences.
    pub fn read(&self, sentences: &[Vec<u32>]) -> Result<State> {
        let (rows, longest) = (sentences.len(), sentences.iter().map(Vec::len).max().unwrap_or(0));
        let padded: Vec<u32> =
            sentences.iter().flat_map(|s| s.iter().copied().chain(std::iter::repeat_n(PAD, longest - s.len()))).collect();
        let mask: Vec<f32> = padded.iter().map(|id| if *id == PAD { f32::NEG_INFINITY } else { 0.0 }).collect();
        let mask = Tensor::from_vec(mask, (rows, 1, 1, longest), &Device::Cpu)?;
        let mut xs = self.embed(padded, rows, 0)?;
        for layer in &self.encoder {
            let seen = layer.own.forward(&xs, &layer.own.memory(&xs)?, Some(&mask))?;
            xs = layer.think(&layer.own_norm.forward(&(seen + xs)?)?)?;
        }
        let source = self.decoder.iter().filter_map(|l| l.other.as_ref()).map(|(a, _)| a.memory(&xs));
        Ok(State { own: vec![None; LAYERS], source: source.collect::<Result<_>>()?, mask, length: 0 })
    }

    /// Adds one piece to every row and gives the logarithm of how likely each next piece is.
    pub fn step(&self, last: &[u32], state: &mut State) -> Result<Vec<Vec<f32>>> {
        let mut xs = self.embed(last.to_vec(), last.len(), state.length)?;
        state.length += 1;
        for ((layer, own), source) in self.decoder.iter().zip(&mut state.own).zip(&state.source) {
            let (keys, values) = layer.own.memory(&xs)?;
            let memory = match own.take() {
                Some((k, v)) => (Tensor::cat(&[&k, &keys], 2)?, Tensor::cat(&[&v, &values], 2)?),
                None => (keys, values),
            };
            let seen = layer.own.forward(&xs, &memory, None)?;
            *own = Some(memory);
            xs = layer.own_norm.forward(&(seen + xs)?)?;
            if let Some((attention, norm)) = &layer.other {
                xs = norm.forward(&(attention.forward(&xs, source, Some(&state.mask))? + xs)?)?;
            }
            xs = layer.think(&xs)?;
        }
        let scores = xs.squeeze(1)?.matmul(&self.words.embeddings().t()?)?.broadcast_add(&self.bias)?;
        candle_nn::ops::log_softmax(&scores, D::Minus1)?.to_vec2()
    }
}
