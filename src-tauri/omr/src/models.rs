//! The neural networks, which come from homr. See `LICENSE-MODELS.md`.

use std::path::Path;

use rten::{Model, NodeId, RunOptions, Value, ValueOrView};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensorView, Tensor};

use crate::Error;

/// Networks with one output that gets a grid of numbers from another.
pub struct Network {
    pub(crate) model: Model,
    inputs: Vec<NodeId>,
    outputs: Vec<NodeId>,
}

impl Network {
    fn load(folder: &Path, name: &str) -> Result<Self, Error> {
        let path = folder.join(name);
        let model = Model::load_file(&path)
            .map_err(|e| Error::Model(format!("{}: {e}", path.display())))?;
        let inputs = model.input_ids().to_vec();
        let outputs = model.output_ids().to_vec();
        Ok(Network { model, inputs, outputs })
    }

    /// Runs a network with one input. Returns its outputs, each a flat list.
    pub fn run<const N: usize>(
        &self,
        shape: [usize; N],
        input: &[f32],
        options: Option<&RunOptions>,
    ) -> Result<Vec<Vec<f32>>, Error> {
        let input = NdTensorView::from_data(shape, input);
        let results = self.model.run(vec![(self.inputs[0], input.into())], &self.outputs, options.cloned());
        results.map_err(failed)?.into_iter().map(floats).collect()
    }
}

fn failed(error: impl std::fmt::Display) -> Error {
    Error::Model(error.to_string())
}

fn floats(value: Value) -> Result<Vec<f32>, Error> {
    let tensor: Tensor<f32> = value.try_into().map_err(failed)?;
    Ok(tensor.to_vec())
}

pub struct Models {
    /// Which pixels of a page are staff lines, stems, noteheads and so on.
    pub segmentation: Network,
    /// Whether two staves belong together.
    pub staff_relations: Network,
    /// The numbers of time signatures and of rests for several measures.
    pub numbers: Network,
    /// Looks at the picture of a staff.
    pub encoder: Network,
    /// Tells what is on it, symbol by symbol.
    pub decoder: Decoder,
    /// Where there are clefs and accidentals on a staff.
    pub signs: Network,
    /// Where there is text on a page.
    pub text_places: Network,
    /// Reads a line of text.
    pub text: TextReader,
}

impl Models {
    pub fn load(folder: &Path) -> Result<Self, Error> {
        std::thread::scope(|scope| {
            let load = |name| scope.spawn(move || Network::load(folder, name));
            let segmentation = load("segmentation.onnx");
            let encoder = load("encoder.onnx");
            let decoder = load("decoder.onnx");
            let join = |thread: std::thread::ScopedJoinHandle<'_, Result<Network, Error>>| {
                thread.join().unwrap_or_else(|_| Err(Error::Model("broken model".into())))
            };
            Ok(Models {
                segmentation: join(segmentation)?,
                staff_relations: Network::load(folder, "staff_relations.onnx")?,
                numbers: Network::load(folder, "numbers.onnx")?,
                encoder: join(encoder)?,
                decoder: Decoder::new(join(decoder)?)?,
                signs: Network::load(folder, "signs.onnx")?,
                text_places: Network::load(folder, "text_places.onnx")?,
                text: TextReader::load(folder)?,
            })
        })
    }
}

const LAYERS: usize = 32;
const HEADS: usize = 8;
const HEAD_SIZE: usize = 64;
/// The numbers of the output branches: rhythm, pitch, lift, position, articulation and slur.
const BRANCHES: [&str; 6] = [
    "out_rhythms",
    "out_pitchs",
    "out_lifts",
    "out_positions",
    "out_articulations",
    "out_slurs",
];
const FEEDBACK: [(&str, usize); 5] =
    [("rhythms", 0), ("pitchs", 1), ("lifts", 2), ("articulations", 4), ("slurs", 5)];
/// The branch that tells how much a note is raised.
const LIFT: usize = 2;
const START: usize = 1;
const END: usize = 2;
/// Longer than any staff the decoder was trained with.
const MOST_SYMBOLS: usize = 608;

/// What the decoder tells about one symbol.
pub struct Decoded {
    /// Best number of every branch.
    pub branches: [usize; 6],
    /// Roughly where in the picture it looked, in pixels.
    pub place: (f32, f32),
    /// The likelihood of the best number for the lift.
    pub lift_certainty: f32,
}

pub struct Decoder {
    network: Network,
    feedback: Vec<(NodeId, usize)>,
    context: NodeId,
    step: NodeId,
    cache: Vec<NodeId>,
    results: Vec<NodeId>,
}

impl Decoder {
    fn new(network: Network) -> Result<Self, Error> {
        let id = |name: &str| network.model.node_id(name).map_err(failed);
        let ids = |prefix: &str| -> Result<Vec<NodeId>, Error> {
            (0..LAYERS).map(|i| id(&format!("{prefix}{i}"))).collect()
        };
        let mut results: Vec<NodeId> = BRANCHES.iter().map(|n| id(n)).collect::<Result<_, _>>()?;
        results.push(id("attention")?);
        results.extend(ids("cache_out")?);
        Ok(Decoder {
            feedback: FEEDBACK.iter().map(|(n, i)| Ok((id(n)?, *i))).collect::<Result<_, Error>>()?,
            context: id("context")?,
            step: id("cache_len")?,
            cache: ids("cache_in")?,
            results,
            network,
        })
    }

    /// Reads the symbols of a staff from what the encoder saw. `correct` may change each of them
    /// before the decoder goes on from it.
    pub fn read(
        &self,
        seen: &[f32],
        shape: [usize; 3],
        options: &RunOptions,
        mut correct: impl FnMut(&mut [usize; 6], (f32, f32)),
    ) -> Result<Vec<Decoded>, Error> {
        let seen = NdTensorView::from_data(shape, seen);
        let mut cache: Vec<Value> =
            (0..LAYERS).map(|_| Tensor::<f32>::zeros(&[1, HEADS, 0, HEAD_SIZE]).into()).collect();
        let mut last = [START, 0, 0, 0, 0, 0];
        let mut symbols = Vec::new();
        for step in 0..MOST_SYMBOLS {
            let mut inputs: Vec<(NodeId, ValueOrView)> = (self.feedback.iter())
                .map(|&(id, branch)| (id, Tensor::from_data(&[1, 1], vec![last[branch] as i32]).into()))
                .collect();
            // After the first step what matters is in the cache.
            let context = if step == 0 { seen.view() } else { seen.slice((.., ..1)) };
            inputs.push((self.context, context.into()));
            inputs.push((self.step, Tensor::from_data(&[1], vec![step as i32]).into()));
            for (&id, value) in self.cache.iter().zip(std::mem::take(&mut cache)) {
                inputs.push((id, value.into()));
            }
            let results = self.network.model.run(inputs, &self.results, Some(options.clone()));
            let mut results = results.map_err(failed)?;
            cache = results.split_off(BRANCHES.len() + 1);
            let place = results.pop().map(floats).transpose()?.unwrap_or_default();
            let mut lift_certainty = 1.0;
            for (branch, (best, scores)) in last.iter_mut().zip(results).enumerate() {
                let scores = floats(scores)?;
                *best = best_of(&scores);
                if branch == LIFT {
                    lift_certainty = softmax(&scores)[*best];
                }
            }
            if last[0] == END {
                break;
            }
            let place = match place[..] {
                [x, y, ..] => (x, y),
                _ => (f32::NAN, f32::NAN),
            };
            correct(&mut last, place);
            symbols.push(Decoded { branches: last, place, lift_certainty });
        }
        Ok(symbols)
    }
}

/// Reads pictures of text.
pub struct TextReader {
    network: Network,
    letters: Vec<char>,
}

/// A letter that was read, or a space.
pub struct Letter {
    pub letter: char,
    /// Its middle, as a share of the picture's width.
    pub place: f32,
    pub certainty: f32,
}

impl TextReader {
    fn load(folder: &Path) -> Result<Self, Error> {
        let path = folder.join("letters.txt");
        let letters = std::fs::read_to_string(&path)
            .map_err(|e| Error::Model(format!("{}: {e}", path.display())))?;
        let letters = letters.chars().chain([' ']).collect();
        Ok(TextReader { network: Network::load(folder, "text.onnx")?, letters })
    }

    /// The network looks at the picture in narrow steps and gives the likelihood of every letter for
    /// each. A letter usually takes several steps, and "none" separates equal ones.
    pub fn read(&self, shape: [usize; 4], input: &[f32], options: &RunOptions) -> Result<Vec<Letter>, Error> {
        let scores = self.network.run(shape, input, Some(options))?.swap_remove(0);
        let choices = self.letters.len() + 1;
        let steps = scores.len() / choices;
        let mut read: Vec<Letter> = Vec::new();
        let (mut last, mut first_step) = (0, 0);
        for (step, scores) in scores.chunks_exact(choices).enumerate() {
            let best = best_of(scores);
            if best != last {
                first_step = step;
            }
            if best > 0 {
                let place = ((first_step + step) as f32 / 2.0 + 0.5) / steps as f32;
                let letter = Letter { letter: self.letters[best - 1], place, certainty: scores[best] };
                if best == last {
                    let certainty = letter.certainty.max(read.last().map_or(0.0, |l| l.certainty));
                    read.pop();
                    read.push(Letter { certainty, ..letter });
                } else {
                    read.push(letter);
                }
            }
            last = best;
        }
        Ok(read)
    }
}

/// The index of the highest score.
pub fn best_of(scores: &[f32]) -> usize {
    let best = scores.iter().enumerate().reduce(|a, b| if b.1 > a.1 { b } else { a });
    best.map_or(0, |(i, _)| i)
}

/// Turns a score for yes or no into a probability.
pub fn sigmoid(score: f32) -> f32 {
    1.0 / (1.0 + (-score).exp())
}

/// Turns scores into probabilities.
pub fn softmax(scores: &[f32]) -> Vec<f32> {
    let highest = scores.iter().copied().fold(f32::MIN, f32::max);
    let powers: Vec<f32> = scores.iter().map(|s| (s - highest).exp()).collect();
    let sum: f32 = powers.iter().sum();
    powers.into_iter().map(|p| p / sum).collect()
}
