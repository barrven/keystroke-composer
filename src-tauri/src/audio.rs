//! Real-time playback: a `rustysynth` player driven by a `cpal` output stream.
//!
//! Three threads are involved. Callers (Tauri commands) talk to a control thread over a channel;
//! it owns the output stream and may block on the device. The control thread forwards to the audio
//! callback over a wait-free ring buffer. The callback publishes its position through atomics and
//! never locks, allocates, or frees.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::playback::{Audition, ChannelSetup, Timeline};
use crate::soundfont::built_in_soundfont;

const AUDITION_SECONDS: f64 = 0.45;
/// Silence after which the synthesizer is skipped entirely, so an idle app uses almost no CPU.
const IDLE_SECONDS: f64 = 5.0;
const MASTER_VOLUME: f32 = 1.2;
const RENDER_CHUNK: usize = 512;
const MICROS_BITS: u32 = 40;

/// Playback state shared with the audio callback.
///
/// Each playback has a session number, so a late update from an earlier one can't be mistaken for
/// the current one.
#[derive(Default)]
pub struct PlaybackStatus {
    /// The latest requested session and its start position, written by the control thread.
    /// Packed as session number above `MICROS_BITS`, microseconds below.
    requested: AtomicU64,
    /// Where the audio callback has got to, packed the same way.
    position: AtomicU64,
    /// The latest session that has finished or been stopped.
    finished: AtomicU64,
    /// The output device went away; the stream must be reopened.
    device_lost: AtomicBool,
}

impl PlaybackStatus {
    fn finish(&self, session: u32) {
        self.finished.fetch_max(session as u64, Ordering::AcqRel);
    }

    /// Position of the current playback, or `None` when nothing is playing.
    pub fn seconds(&self) -> Option<f64> {
        let requested = self.requested.load(Ordering::Acquire);
        let session = requested >> MICROS_BITS;
        let stopped = self.finished.load(Ordering::Acquire) >= session;
        if stopped || self.device_lost.load(Ordering::Acquire) {
            return None;
        }
        let position = self.position.load(Ordering::Acquire);
        // Until the callback picks up the new session, it is still at its start.
        let current = if position >> MICROS_BITS == session {
            position
        } else {
            requested
        };
        Some((current & MICROS_MASK) as f64 / 1e6)
    }
}

const MICROS_MASK: u64 = (1 << MICROS_BITS) - 1;

fn pack(session: u32, seconds: f64) -> u64 {
    ((session as u64) << MICROS_BITS) | ((seconds.max(0.0) * 1e6) as u64 & MICROS_MASK)
}

enum PlayerCommand {
    Play {
        timeline: Arc<Timeline>,
        start: f64,
        session: u32,
    },
    Stop,
    Audition(Audition),
}

struct Playing {
    timeline: Arc<Timeline>,
    next_event: usize,
    /// Position in frames from the start of the score.
    frame: u64,
    end_frame: u64,
    session: u32,
}

/// Renders the timeline and auditioned notes to PCM. Owned by the audio callback.
struct Player {
    synth: Synthesizer,
    sample_rate: f64,
    status: Arc<PlaybackStatus>,
    playing: Option<Playing>,
    /// Auditioned notes still sounding, and frames until their release.
    audition: Option<(Audition, u64)>,
    idle_frames: u64,
}

impl Player {
    fn new(
        font: &Arc<SoundFont>,
        sample_rate: u32,
        status: Arc<PlaybackStatus>,
    ) -> Result<Self, String> {
        let mut settings = SynthesizerSettings::new(sample_rate as i32);
        settings.maximum_polyphony = 128;
        let mut synth = Synthesizer::new(font, &settings)
            .map_err(|e| format!("Could not start the synthesizer: {e}"))?;
        synth.set_master_volume(MASTER_VOLUME);
        Ok(Self {
            synth,
            sample_rate: sample_rate as f64,
            status,
            playing: None,
            audition: None,
            idle_frames: u64::MAX,
        })
    }

    fn set_channel(&mut self, setup: &ChannelSetup) {
        let ch = setup.channel as i32;
        self.synth.process_midi_message(ch, 0xB0, 0x00, setup.bank as i32);
        self.synth.process_midi_message(ch, 0xC0, setup.program as i32, 0);
        self.synth.process_midi_message(ch, 0xB0, 0x07, setup.volume as i32);
        self.synth.process_midi_message(ch, 0xB0, 0x0A, setup.pan as i32);
    }

    fn release_audition(&mut self) {
        if let Some((old, _)) = self.audition.take() {
            for &key in old.keys() {
                self.synth.note_off(old.setup.channel as i32, key as i32);
            }
        }
    }

    fn handle(&mut self, command: PlayerCommand) {
        self.idle_frames = 0;
        match command {
            PlayerCommand::Play {
                timeline,
                start,
                session,
            } => {
                self.audition = None;
                self.synth.note_off_all(false);
                for setup in &timeline.channels {
                    self.set_channel(setup);
                }
                self.playing = Some(Playing {
                    next_event: timeline.events.partition_point(|e| e.seconds < start),
                    frame: (start * self.sample_rate).round() as u64,
                    end_frame: (timeline.duration * self.sample_rate).round() as u64,
                    timeline,
                    session,
                });
            }
            PlayerCommand::Stop => {
                self.playing = None;
                self.audition = None;
                self.synth.note_off_all(false);
            }
            PlayerCommand::Audition(notes) => {
                self.release_audition();
                self.set_channel(&notes.setup);
                for &key in notes.keys() {
                    self.synth.note_on(
                        notes.setup.channel as i32,
                        key as i32,
                        notes.velocity as i32,
                    );
                }
                let frames = (AUDITION_SECONDS * self.sample_rate) as u64;
                self.audition = Some((notes, frames));
            }
        }
    }

    /// Fires everything due now and returns how many frames can be rendered before the next event.
    fn advance_to_next_event(&mut self, wanted: usize) -> usize {
        let mut frames = wanted as u64;

        if matches!(self.audition, Some((_, 0))) {
            self.release_audition();
        }
        if let Some((_, left)) = &self.audition {
            frames = frames.min(*left);
        }

        if let Some(p) = &mut self.playing {
            while let Some(e) = p.timeline.events.get(p.next_event) {
                let due = (e.seconds * self.sample_rate).round() as u64;
                if due > p.frame {
                    frames = frames.min(due - p.frame);
                    break;
                }
                // Velocity zero is a note-off.
                self.synth
                    .note_on(e.channel as i32, e.key as i32, e.velocity as i32);
                p.next_event += 1;
            }
            if p.frame >= p.end_frame && p.next_event == p.timeline.events.len() {
                self.status.finish(p.session);
                self.playing = None;
            } else if p.frame < p.end_frame {
                frames = frames.min(p.end_frame - p.frame);
            }
        }
        frames as usize
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut done = 0;
        while done < left.len() {
            let n = self.advance_to_next_event(left.len() - done);
            let range = done..done + n;

            if self.playing.is_none() && self.audition.is_none() {
                self.idle_frames = self.idle_frames.saturating_add(n as u64);
            }
            if self.idle_frames > (IDLE_SECONDS * self.sample_rate) as u64 {
                left[range.clone()].fill(0.0);
                right[range].fill(0.0);
            } else {
                self.synth.render(&mut left[range.clone()], &mut right[range]);
            }

            if let Some(p) = &mut self.playing {
                p.frame += n as u64;
                self.status.position.store(
                    pack(p.session, p.frame as f64 / self.sample_rate),
                    Ordering::Release,
                );
            }
            if let Some((_, frames_left)) = &mut self.audition {
                *frames_left -= n as u64;
            }
            done += n;
        }
        for sample in left.iter_mut().chain(right) {
            *sample = soft_limit(*sample);
        }
    }
}

/// Leaves normal levels untouched and rounds off peaks that would otherwise clip.
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    if x.abs() <= KNEE {
        x
    } else {
        x.signum() * (KNEE + (1.0 - KNEE) * ((x.abs() - KNEE) / (1.0 - KNEE)).tanh())
    }
}

enum Control {
    Play {
        timeline: Arc<Timeline>,
        start: f64,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Stop,
    Audition(Audition),
}

/// Handle to the audio engine. Cheap to call from any thread; never blocks on the audio callback.
pub struct AudioEngine {
    control: mpsc::Sender<Control>,
    status: Arc<PlaybackStatus>,
}

impl AudioEngine {
    /// Starts the engine in the background. `custom_font` is used instead of the built-in sound
    /// when that file exists.
    pub fn start(custom_font: Option<PathBuf>) -> Self {
        let (control, requests) = mpsc::channel();
        let status = Arc::new(PlaybackStatus::default());
        let thread_status = Arc::clone(&status);
        thread::spawn(move || control_loop(requests, thread_status, custom_font));
        Self { control, status }
    }

    /// Plays from `start` seconds, replacing anything already playing.
    pub fn play(&self, timeline: Arc<Timeline>, start: f64) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.control
            .send(Control::Play {
                timeline,
                start,
                reply,
            })
            .map_err(|_| "The audio engine is not running".to_string())?;
        result
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| "The audio device did not respond".to_string())?
    }

    pub fn stop(&self) {
        let _ = self.control.send(Control::Stop);
        // Report "stopped" at once instead of waiting for the next audio buffer.
        let session = self.status.requested.load(Ordering::Acquire) >> MICROS_BITS;
        self.status.finish(session as u32);
    }

    pub fn audition(&self, notes: Audition) {
        let _ = self.control.send(Control::Audition(notes));
    }

    pub fn position(&self) -> Option<f64> {
        self.status.seconds()
    }
}

struct Output {
    _stream: cpal::Stream,
    player: rtrb::Producer<PlayerCommand>,
}

fn control_loop(
    requests: mpsc::Receiver<Control>,
    status: Arc<PlaybackStatus>,
    custom_font: Option<PathBuf>,
) {
    let font = load_font(custom_font.as_deref());
    let mut output: Option<Output> = None;
    let mut session = 0u32;
    // Timelines are kept here until the callback has let go, so it never frees memory itself.
    let mut timelines: Vec<Arc<Timeline>> = Vec::new();

    let ensure_open = |output: &mut Option<Output>| -> Result<(), String> {
        if status.device_lost.load(Ordering::Acquire) {
            *output = None;
        }
        if output.is_none() {
            let font = font.as_ref().map_err(Clone::clone)?;
            *output = Some(open_output(font, &status)?);
        }
        Ok(())
    };

    // Open the device up front so the first note sounds without delay. Any failure is reported
    // when the user presses play.
    let _ = ensure_open(&mut output);

    while let Ok(request) = requests.recv() {
        timelines.retain(|t| Arc::strong_count(t) > 1);
        match request {
            Control::Play {
                timeline,
                start,
                reply,
            } => {
                let result = ensure_open(&mut output).and_then(|()| {
                    session += 1;
                    timelines.push(Arc::clone(&timeline));
                    status
                        .requested
                        .store(pack(session, start), Ordering::Release);
                    send(
                        &mut output,
                        PlayerCommand::Play {
                            timeline,
                            start,
                            session,
                        },
                    )
                });
                if result.is_err() {
                    status.finish(session);
                }
                let _ = reply.send(result);
            }
            Control::Stop => {
                let _ = send(&mut output, PlayerCommand::Stop);
                status.finish(session);
            }
            Control::Audition(notes) => {
                if ensure_open(&mut output).is_ok() {
                    let _ = send(&mut output, PlayerCommand::Audition(notes));
                }
            }
        }
    }
}

fn send(output: &mut Option<Output>, command: PlayerCommand) -> Result<(), String> {
    match output {
        Some(o) => o
            .player
            .push(command)
            .map_err(|_| "The audio device is not responding".to_string()),
        None => Ok(()),
    }
}

fn load_font(custom: Option<&Path>) -> Result<Arc<SoundFont>, String> {
    if let Some(path) = custom.filter(|p| p.is_file()) {
        let mut file = File::open(path)
            .map_err(|e| format!("Could not open the SoundFont {}: {e}", path.display()))?;
        return SoundFont::new(&mut std::io::BufReader::new(&mut file))
            .map(Arc::new)
            .map_err(|e| format!("Could not read the SoundFont {}: {e}", path.display()));
    }
    SoundFont::new(&mut built_in_soundfont().as_slice())
        .map(Arc::new)
        .map_err(|e| format!("Could not load the built-in sound: {e}"))
}

fn open_output(font: &Arc<SoundFont>, status: &Arc<PlaybackStatus>) -> Result<Output, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("No audio output device was found")?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("Could not use the audio output device: {e}"))?;

    status.device_lost.store(false, Ordering::Release);
    let player = Player::new(font, config.sample_rate(), Arc::clone(status))?;
    let (producer, consumer) = rtrb::RingBuffer::new(64);
    let format = config.sample_format();
    let (cfg, st) = (config.into(), Arc::clone(status));
    let stream = match format {
        SampleFormat::F32 => build_stream::<f32>(&device, cfg, player, consumer, st),
        SampleFormat::I32 => build_stream::<i32>(&device, cfg, player, consumer, st),
        SampleFormat::I24 => build_stream::<cpal::I24>(&device, cfg, player, consumer, st),
        SampleFormat::I16 => build_stream::<i16>(&device, cfg, player, consumer, st),
        SampleFormat::U16 => build_stream::<u16>(&device, cfg, player, consumer, st),
        other => return Err(format!("Unsupported audio format: {other}")),
    }
    .and_then(|stream| stream.play().map(|()| stream))
    .map_err(|e| format!("Could not start audio output: {e}"))?;

    Ok(Output {
        _stream: stream,
        player: producer,
    })
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut player: Player,
    mut commands: rtrb::Consumer<PlayerCommand>,
    status: Arc<PlaybackStatus>,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = config.channels as usize;
    let mut left = [0f32; RENDER_CHUNK];
    let mut right = [0f32; RENDER_CHUNK];
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            while let Ok(command) = commands.pop() {
                player.handle(command);
            }
            for block in data.chunks_mut(RENDER_CHUNK * channels) {
                let frames = block.len() / channels;
                player.render(&mut left[..frames], &mut right[..frames]);
                for (i, frame) in block.chunks_mut(channels).enumerate() {
                    if let [only] = frame {
                        *only = T::from_sample((left[i] + right[i]) * 0.5);
                        continue;
                    }
                    for (c, out) in frame.iter_mut().enumerate() {
                        // Front left and right; any surround channels stay silent.
                        *out = T::from_sample(match c {
                            0 => left[i],
                            1 => right[i],
                            _ => 0.0,
                        });
                    }
                }
            }
        },
        move |error: cpal::Error| match error.kind() {
            // The stream keeps running after these.
            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
            _ => status.device_lost.store(true, Ordering::Release),
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Articulations, NoteEvent, Score, StaffItem};
    use crate::playback::{audition, build_timeline};

    const RATE: u32 = 48_000;

    fn score(positions: &[i32]) -> Score {
        let mut score = Score::new_starter();
        for &pos in positions {
            score.staves[0].items.push(StaffItem::Note(NoteEvent {
                pos,
                duration: Default::default(),
                accidental: None,
                tie: false,
                slur: false,
                articulations: Articulations::default(),
                beam: Default::default(),
            }));
        }
        score
    }

    fn player() -> Player {
        let font = load_font(None).expect("built-in font");
        Player::new(&font, RATE, Arc::default()).expect("player")
    }

    fn play(player: &mut Player, score: &Score, start: f64) {
        player.status.requested.store(pack(1, start), Ordering::Release);
        player.handle(PlayerCommand::Play {
            timeline: Arc::new(build_timeline(score)),
            start,
            session: 1,
        });
    }

    /// Renders in uneven blocks, as a real device might ask for.
    fn render(player: &mut Player, seconds: f64) -> Vec<f32> {
        let mut out = Vec::new();
        let total = (seconds * RATE as f64) as usize;
        for size in [441, 512, 97].iter().cycle() {
            let n = (*size).min(total - out.len());
            if n == 0 {
                return out;
            }
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            player.render(&mut l, &mut r);
            out.extend(l);
        }
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Strength of one frequency in the signal (Goertzel).
    fn tone(x: &[f32], freq: f64) -> f64 {
        let w = std::f64::consts::TAU * freq / RATE as f64;
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for &v in x {
            (a, b) = (v as f64 + 2.0 * w.cos() * a - b, a);
        }
        (a * a + b * b - 2.0 * w.cos() * a * b).sqrt() / x.len() as f64
    }

    fn loudest_key(x: &[f32]) -> i32 {
        let level = |k: i32| tone(x, 440.0 * 2f64.powf((k as f64 - 69.0) / 12.0));
        (36..96).max_by(|a, b| level(*a).total_cmp(&level(*b))).unwrap()
    }

    #[test]
    fn renders_the_written_pitches_in_time() {
        let mut p = player();
        play(&mut p, &score(&[0, -2, 3]), 0.0); // B4 G4 E5, half a second each
        let audio = render(&mut p, 1.5);
        let beat = RATE as usize / 2;
        let heard: Vec<i32> = (0..3)
            .map(|i| loudest_key(&audio[i * beat + 4800..(i + 1) * beat - 2400]))
            .collect();
        assert_eq!(heard, vec![71, 67, 76]);
        assert!(audio.iter().all(|v| v.abs() <= 1.0));
        assert!(rms(&audio) > 0.02, "too quiet: {}", rms(&audio));
    }

    #[test]
    fn starts_from_the_middle() {
        let mut p = player();
        play(&mut p, &score(&[0, -2]), 0.5);
        assert_eq!(loudest_key(&render(&mut p, 0.4)[4800..]), 67);
    }

    #[test]
    fn reports_position_then_finishes_and_falls_silent() {
        let mut p = player();
        let status = Arc::clone(&p.status);
        assert_eq!(status.seconds(), None);
        play(&mut p, &score(&[0, 1]), 0.0);
        render(&mut p, 0.75);
        assert!((status.seconds().unwrap() - 0.75).abs() < 1e-3);
        render(&mut p, 0.5);
        assert_eq!(status.seconds(), None);
        render(&mut p, 6.0);
        assert_eq!(rms(&render(&mut p, 0.1)), 0.0);
    }

    #[test]
    fn stop_silences_held_notes() {
        let mut p = player();
        play(&mut p, &score(&[0, 0, 0, 0]), 0.0);
        let before = rms(&render(&mut p, 0.3));
        p.handle(PlayerCommand::Stop);
        render(&mut p, 1.5);
        assert!(rms(&render(&mut p, 0.1)) < before * 0.01);
    }

    #[test]
    fn audition_sounds_briefly() {
        let mut p = player();
        p.handle(PlayerCommand::Audition(audition(&score(&[0]), 0, 3).unwrap()));
        assert_eq!(loudest_key(&render(&mut p, 0.4)[4800..]), 71);
        render(&mut p, 2.0);
        assert!(rms(&render(&mut p, 0.1)) < 1e-3);
    }

    #[test]
    fn custom_soundfont_is_used_when_present() {
        let path = std::env::temp_dir().join(format!("kc-font-{}.sf2", std::process::id()));
        assert!(load_font(Some(&path)).is_ok()); // missing: built-in sound
        std::fs::write(&path, built_in_soundfont()).unwrap();
        let valid = load_font(Some(&path));
        std::fs::write(&path, b"not a soundfont").unwrap();
        let broken = load_font(Some(&path));
        std::fs::remove_file(&path).unwrap();
        assert!(valid.is_ok());
        assert!(broken.unwrap_err().contains("Could not read the SoundFont"));
    }

    #[test]
    fn loud_chords_do_not_clip() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert!(soft_limit(4.0) <= 1.0 && soft_limit(-4.0) >= -1.0);
    }
}
