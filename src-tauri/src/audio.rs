//! Real-time playback: a `rustysynth` player driven by a `cpal` output stream.
//!
//! Three threads are involved. Callers (Tauri commands) talk to a control thread over a channel;
//! it owns the output stream and may block on the device. The control thread forwards to the audio
//! callback over a wait-free ring buffer. It also unpacks instrument sounds as they are needed and
//! hands the callback a new synthesizer that has them. The callback publishes its position through atomics and
//! never locks, allocates, or frees.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::mixer::ChannelSetup;
use crate::playback::{Audition, Timeline};
use crate::soundfont::{Bank, Sound};

const AUDITION_SECONDS: f64 = 0.45;
/// Silence after which the synthesizer is skipped entirely, so an idle app uses almost no CPU.
const IDLE_SECONDS: f64 = 5.0;
const MASTER_VOLUME: f32 = 1.8;
/// How much of the way to a new volume each sample goes, so that changing it doesn't crackle.
const VOLUME_GLIDE: f32 = 0.002;
/// Sounds kept unpacked for scores that no longer use them, to switch back quickly.
const KEPT_SOUNDS: usize = 16;
const RENDER_CHUNK: usize = 512;
const MICROS_BITS: u32 = 40;
/// How often to check, while playing, that the sound still goes to the right device.
const DEVICE_CHECK: Duration = Duration::from_millis(300);
/// Checks in a row without a usable device before playback ends. Windows needs a moment to settle
/// on another device after one is unplugged.
const DEVICE_ATTEMPTS: u32 = 10;

/// Playback state shared with the audio callback.
///
/// Each playback has a session number, so a late update from an earlier one can't be mistaken for
/// the current one.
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
    /// What every sample is multiplied by, as the bits of an `f32`.
    gain: AtomicU32,
    /// `f32` bits: seconds of the timeline that pass in a second.
    speed: AtomicU32,
}

impl Default for PlaybackStatus {
    fn default() -> Self {
        Self {
            requested: AtomicU64::default(),
            position: AtomicU64::default(),
            finished: AtomicU64::default(),
            device_lost: AtomicBool::default(),
            gain: AtomicU32::new(1f32.to_bits()),
            speed: AtomicU32::new(1f32.to_bits()),
        }
    }
}

impl PlaybackStatus {
    fn speed(&self) -> f64 {
        f64::from(f32::from_bits(self.speed.load(Ordering::Relaxed)))
    }

    /// `speed` must be more than zero.
    fn set_speed(&self, speed: f64) {
        self.speed.store((speed as f32).to_bits(), Ordering::Relaxed);
    }

    fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }

    /// Hearing is not linear, so the middle of the scale is a quarter of the level.
    fn set_volume(&self, percent: u8) {
        let part = f32::from(percent.min(100)) / 100.0;
        self.gain.store((part * part).to_bits(), Ordering::Relaxed);
    }

    fn finish(&self, session: u32) {
        self.finished.fetch_max(session as u64, Ordering::AcqRel);
    }

    /// Position of the current playback, or `None` when nothing is playing.
    pub fn seconds(&self) -> Option<f64> {
        let requested = self.requested.load(Ordering::Acquire);
        let session = requested >> MICROS_BITS;
        if self.finished.load(Ordering::Acquire) >= session {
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
    /// Changes an instrument, also while playing.
    SetChannel(ChannelSetup),
    /// Which staves are not heard.
    SetSilent(Arc<Vec<bool>>),
    /// Replaces the synthesizer with one that has more instruments.
    SetSynth(Box<Synthesizer>),
}

struct Playing {
    timeline: Arc<Timeline>,
    next_event: usize,
    /// Position in frames from the start of the score.
    frame: f64,
    end_frame: f64,
    session: u32,
}

/// Renders the timeline and auditioned notes to PCM. Owned by the audio callback.
struct Player {
    synth: Box<Synthesizer>,
    /// Hands replaced synthesizers back to the control thread, so that it frees them.
    retired: rtrb::Producer<Box<Synthesizer>>,
    channels: [Option<ChannelSetup>; Synthesizer::CHANNEL_COUNT],
    silent: Arc<Vec<bool>>,
    sample_rate: f64,
    status: Arc<PlaybackStatus>,
    playing: Option<Playing>,
    /// Auditioned notes still sounding, and frames until their release.
    audition: Option<(Audition, u64)>,
    idle_frames: u64,
    /// The volume as it is now, on its way to `PlaybackStatus::gain`.
    gain: f32,
}

impl Player {
    fn new(
        synth: Box<Synthesizer>,
        retired: rtrb::Producer<Box<Synthesizer>>,
        silent: Arc<Vec<bool>>,
        sample_rate: u32,
        status: Arc<PlaybackStatus>,
    ) -> Self {
        Self {
            synth,
            retired,
            channels: [None; Synthesizer::CHANNEL_COUNT],
            silent,
            sample_rate: sample_rate as f64,
            gain: status.gain(),
            status,
            playing: None,
            audition: None,
            idle_frames: u64::MAX,
        }
    }

    fn set_channel(&mut self, setup: &ChannelSetup) {
        self.channels[setup.channel as usize] = Some(*setup);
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
                    frame: (start * self.sample_rate).round(),
                    end_frame: (timeline.duration * self.sample_rate).round(),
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
            PlayerCommand::SetChannel(setup) => self.set_channel(&setup),
            PlayerCommand::SetSilent(silent) => {
                if let Some(p) = &self.playing {
                    for (staff, setup) in p.timeline.channels.iter().enumerate() {
                        if is_silent(&silent, staff) && !is_silent(&self.silent, staff) {
                            self.synth.note_off_all_channel(setup.channel as i32, false);
                        }
                    }
                }
                self.silent = silent;
            }
            PlayerCommand::SetSynth(synth) => {
                let old = std::mem::replace(&mut self.synth, synth);
                // The control thread empties this queue before every new synthesizer.
                let _ = self.retired.push(old);
                self.audition = None;
                for setup in self.channels.into_iter().flatten() {
                    self.set_channel(&setup);
                }
            }
        }
    }

    /// Fires everything due now and returns how many frames can be rendered before the next event.
    fn advance_to_next_event(&mut self, wanted: usize, speed: f64) -> usize {
        let mut frames = wanted as u64;

        if matches!(self.audition, Some((_, 0))) {
            self.release_audition();
        }
        if let Some((_, left)) = &self.audition {
            frames = frames.min(*left);
        }

        if let Some(p) = &mut self.playing {
            while let Some(e) = p.timeline.events.get(p.next_event) {
                let due = (e.seconds * self.sample_rate).round();
                if due > p.frame {
                    frames = frames.min(((due - p.frame) / speed).ceil() as u64);
                    break;
                }
                // Velocity zero is a note-off.
                if !is_silent(&self.silent, e.staff) {
                    self.synth
                        .note_on(e.channel as i32, e.key as i32, e.velocity as i32);
                }
                p.next_event += 1;
            }
            if p.frame >= p.end_frame && p.next_event == p.timeline.events.len() {
                self.status.finish(p.session);
                self.playing = None;
            } else if p.frame < p.end_frame {
                frames = frames.min(((p.end_frame - p.frame) / speed).ceil() as u64);
            }
        }
        frames as usize
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let speed = self.status.speed();
        let mut done = 0;
        while done < left.len() {
            let n = self.advance_to_next_event(left.len() - done, speed);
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
                p.frame += n as f64 * speed;
                self.status.position.store(
                    pack(p.session, p.frame / self.sample_rate),
                    Ordering::Release,
                );
            }
            if let Some((_, frames_left)) = &mut self.audition {
                *frames_left -= n as u64;
            }
            done += n;
        }
        let gain = self.status.gain();
        for (l, r) in left.iter_mut().zip(right) {
            self.gain += (gain - self.gain) * VOLUME_GLIDE;
            *l = soft_limit(*l * self.gain);
            *r = soft_limit(*r * self.gain);
        }
    }
}

fn is_silent(silent: &[bool], staff: usize) -> bool {
    silent.get(staff).copied().unwrap_or(false)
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
    Prepare(Vec<ChannelSetup>),
    SetChannel(ChannelSetup),
    SetSilent(Vec<bool>),
}

/// Handle to the audio engine. Cheap to call from any thread; never blocks on the audio callback.
pub struct AudioEngine {
    control: mpsc::Sender<Control>,
    status: Arc<PlaybackStatus>,
}

impl AudioEngine {
    /// Starts the engine in the background. `custom_font` is used instead of the bundled sounds
    /// when that file exists.
    pub fn start(custom_font: Option<PathBuf>, volume: u8) -> Self {
        let (control, requests) = mpsc::channel();
        let status = Arc::new(PlaybackStatus::default());
        status.set_volume(volume);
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

    /// Sets the volume of everything, in percent, also while playing.
    pub fn set_volume(&self, percent: u8) {
        self.status.set_volume(percent);
    }

    /// Speeds up or slows down what is playing, and everything played later.
    pub fn set_speed(&self, speed: f64) {
        self.status.set_speed(speed);
    }

    pub fn audition(&self, notes: Audition) {
        let _ = self.control.send(Control::Audition(notes));
    }

    /// Unpacks the instruments a score uses ahead of time, so that it starts playing at once.
    pub fn prepare(&self, channels: Vec<ChannelSetup>) {
        let _ = self.control.send(Control::Prepare(channels));
    }

    /// Changes the instrument of one channel, also while playing.
    pub fn set_channel(&self, setup: ChannelSetup) {
        let _ = self.control.send(Control::SetChannel(setup));
    }

    /// Sets which staves are not heard, also while playing.
    pub fn set_silent(&self, silent: Vec<bool>) {
        let _ = self.control.send(Control::SetSilent(silent));
    }

    pub fn position(&self) -> Option<f64> {
        self.status.seconds()
    }
}

struct Output {
    _stream: Option<cpal::Stream>,
    /// The device it plays on, if another one being chosen in the system has to be noticed here.
    device: Option<cpal::DeviceId>,
    /// The latest session it was told to play.
    session: u32,
    player: rtrb::Producer<PlayerCommand>,
    retired: rtrb::Consumer<Box<Synthesizer>>,
    sample_rate: u32,
}

/// Where instrument sounds come from.
enum Sounds {
    /// The user's own SoundFont, loaded whole.
    Custom(Arc<SoundFont>),
    /// The bundled sounds, unpacked as they are needed.
    Bundled {
        bank: Bank<'static>,
        unpacked: BTreeSet<Sound>,
        font: Arc<SoundFont>,
    },
}

impl Sounds {
    fn load(custom: Option<&Path>) -> Result<Self, String> {
        if let Some(path) = custom.filter(|p| p.is_file()) {
            let file = File::open(path)
                .map_err(|e| format!("Could not open the SoundFont {}: {e}", path.display()))?;
            return SoundFont::new(&mut std::io::BufReader::new(file))
                .map(|font| Sounds::Custom(Arc::new(font)))
                .map_err(|e| format!("Could not read the SoundFont {}: {e}", path.display()));
        }
        let bank = Bank::bundled();
        let unpacked = BTreeSet::from([Sound::Program(0)]);
        let font = unpack(&bank, &unpacked)?;
        Ok(Sounds::Bundled {
            bank,
            unpacked,
            font,
        })
    }

    fn font(&self) -> &Arc<SoundFont> {
        match self {
            Sounds::Custom(font) | Sounds::Bundled { font, .. } => font,
        }
    }

    /// Makes sure the sounds of `channels` are there. Returns whether the font was replaced.
    fn require(&mut self, channels: &[ChannelSetup]) -> Result<bool, String> {
        let Sounds::Bundled {
            bank,
            unpacked,
            font,
        } = self
        else {
            return Ok(false);
        };
        let needed: BTreeSet<Sound> = channels.iter().map(ChannelSetup::sound).collect();
        if needed.is_subset(unpacked) {
            return Ok(false);
        }
        let together: BTreeSet<Sound> = needed.union(unpacked).copied().collect();
        let next = if together.len() <= KEPT_SOUNDS {
            together
        } else {
            needed
        };
        *font = unpack(bank, &next)?;
        *unpacked = next;
        Ok(true)
    }
}

fn unpack(bank: &Bank, sounds: &BTreeSet<Sound>) -> Result<Arc<SoundFont>, String> {
    let file = bank.sf2_with(sounds)?;
    SoundFont::new(&mut file.as_slice())
        .map(Arc::new)
        .map_err(|e| format!("Could not load the instrument sounds: {e}"))
}

fn new_synth(font: &Arc<SoundFont>, sample_rate: u32) -> Result<Box<Synthesizer>, String> {
    let mut settings = SynthesizerSettings::new(sample_rate as i32);
    settings.maximum_polyphony = 128;
    let mut synth = Synthesizer::new(font, &settings)
        .map_err(|e| format!("Could not start the synthesizer: {e}"))?;
    synth.set_master_volume(MASTER_VOLUME);
    Ok(Box::new(synth))
}

/// Opens the device; replaced in tests, which have none.
type OpenOutput =
    fn(&Arc<SoundFont>, Arc<Vec<bool>>, &Arc<PlaybackStatus>) -> Result<Output, String>;

/// Everything the control thread owns.
struct Controller {
    open: OpenOutput,
    sounds: Result<Sounds, String>,
    output: Option<Output>,
    status: Arc<PlaybackStatus>,
    /// Channels of the current score, whose sounds must stay available.
    score_channels: Vec<ChannelSetup>,
    silent: Arc<Vec<bool>>,
    session: u32,
    // Kept here until the callback has let go, so it never frees memory itself.
    timelines: Vec<Arc<Timeline>>,
    old_silent: Vec<Arc<Vec<bool>>>,
    /// Failed attempts in a row to carry on playing on another device.
    failed_moves: u32,
}

impl Controller {
    fn new(sounds: Result<Sounds, String>, status: Arc<PlaybackStatus>, open: OpenOutput) -> Self {
        Self {
            open,
            sounds,
            output: None,
            status,
            score_channels: Vec::new(),
            silent: Arc::default(),
            session: 0,
            timelines: Vec::new(),
            old_silent: Vec::new(),
            failed_moves: 0,
        }
    }

    /// Opens the device if needed and makes sure it can play `channels`.
    fn ready(&mut self, channels: &[ChannelSetup]) -> Result<(), String> {
        if self.must_reopen() {
            self.output = None;
        }
        let sounds = self.sounds.as_mut().map_err(|e| e.clone())?;
        let mut wanted = self.score_channels.clone();
        wanted.extend_from_slice(channels);
        let replaced = sounds.require(&wanted)?;
        match &mut self.output {
            None => {
                let silent = Arc::clone(&self.silent);
                self.output = Some((self.open)(sounds.font(), silent, &self.status)?);
            }
            Some(output) if replaced => {
                while output.retired.pop().is_ok() {}
                let synth = new_synth(sounds.font(), output.sample_rate)?;
                send(&mut self.output, PlayerCommand::SetSynth(synth))?;
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// Whether the device is gone, or another one was chosen in the system.
    fn must_reopen(&self) -> bool {
        let Some(output) = &self.output else {
            return false;
        };
        self.status.device_lost.load(Ordering::Acquire)
            || (output.device.is_some() && output.device != default_device_id())
    }

    /// Carries on playing where it was if the sound has to go to another device.
    fn follow_device(&mut self) {
        let interrupted = match &self.output {
            Some(output) => output.session != self.session || self.must_reopen(),
            None => true,
        };
        let Some(seconds) = self.status.seconds().filter(|_| interrupted) else {
            return;
        };
        match self.resume(seconds) {
            Ok(()) => self.failed_moves = 0,
            Err(_) => {
                self.failed_moves += 1;
                if self.failed_moves >= DEVICE_ATTEMPTS {
                    self.status.finish(self.session);
                }
            }
        }
    }

    fn resume(&mut self, start: f64) -> Result<(), String> {
        self.ready(&[])?;
        let mut timeline = Arc::clone(self.timelines.last().ok_or("Nothing was playing")?);
        // Instruments may have been changed since it started.
        if timeline.channels != self.score_channels {
            Arc::make_mut(&mut timeline).channels = self.score_channels.clone();
            self.timelines.push(Arc::clone(&timeline));
        }
        self.start(timeline, start)
    }

    fn play(&mut self, timeline: Arc<Timeline>, start: f64) -> Result<(), String> {
        self.score_channels = timeline.channels.clone();
        self.ready(&[])?;
        self.session += 1;
        self.failed_moves = 0;
        self.timelines.push(Arc::clone(&timeline));
        self.status
            .requested
            .store(pack(self.session, start), Ordering::Release);
        self.start(timeline, start)
    }

    /// Has the audio callback play the current session from `start`.
    fn start(&mut self, timeline: Arc<Timeline>, start: f64) -> Result<(), String> {
        let session = self.session;
        let command = PlayerCommand::Play {
            timeline,
            start,
            session,
        };
        send(&mut self.output, command)?;
        if let Some(output) = &mut self.output {
            output.session = session;
        }
        Ok(())
    }

    fn handle(&mut self, request: Control) {
        // The latest one may have to be continued on another device.
        let _latest = self.timelines.last().cloned();
        self.timelines.retain(|t| Arc::strong_count(t) > 1);
        self.old_silent.retain(|s| Arc::strong_count(s) > 1);
        match request {
            Control::Play {
                timeline,
                start,
                reply,
            } => {
                let result = self.play(timeline, start);
                if result.is_err() {
                    self.status.finish(self.session);
                }
                let _ = reply.send(result);
            }
            Control::Stop => {
                let _ = send(&mut self.output, PlayerCommand::Stop);
                self.status.finish(self.session);
            }
            Control::Audition(notes) => {
                if self.ready(&[notes.setup]).is_ok() {
                    let _ = send(&mut self.output, PlayerCommand::Audition(notes));
                }
            }
            Control::Prepare(channels) => {
                self.score_channels = channels;
                // Any failure is reported when the user presses play.
                let _ = self.ready(&[]);
            }
            Control::SetChannel(setup) => {
                if self.ready(&[setup]).is_ok() {
                    let _ = send(&mut self.output, PlayerCommand::SetChannel(setup));
                }
            }
            Control::SetSilent(silent) => {
                let silent = Arc::new(silent);
                let old = std::mem::replace(&mut self.silent, Arc::clone(&silent));
                self.old_silent.push(old);
                let _ = send(&mut self.output, PlayerCommand::SetSilent(silent));
            }
        }
    }
}

fn control_loop(
    requests: mpsc::Receiver<Control>,
    status: Arc<PlaybackStatus>,
    custom_font: Option<PathBuf>,
) {
    let sounds = Sounds::load(custom_font.as_deref());
    let mut controller = Controller::new(sounds, status, open_output);
    // Open the device up front so the first note sounds without delay. Any failure is reported
    // when the user presses play.
    let _ = controller.ready(&[]);
    loop {
        if controller.status.seconds().is_none() {
            let Ok(request) = requests.recv() else { return };
            controller.handle(request);
            continue;
        }
        match requests.recv_timeout(DEVICE_CHECK) {
            Ok(request) => controller.handle(request),
            Err(mpsc::RecvTimeoutError::Timeout) => controller.follow_device(),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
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

/// The device chosen in the system, and its id if `must_reopen` has to compare it.
///
/// On Windows this is the device itself and not cpal's "default device". That one is opened with
/// `ActivateAudioInterfaceAsync`, which can fail with "Cannot change thread mode after it is set"
/// after devices were switched: cpal's own listener for such changes seems to initialize COM in
/// the wrong mode on a thread that Windows uses for opening devices, too. A device opened directly
/// needs neither, but stays in use when another one is chosen, so that has to be checked here.
#[cfg(windows)]
fn output_device() -> Option<(cpal::Device, Option<cpal::DeviceId>)> {
    let id = default_device_id()?;
    let device = cpal::default_host().device_by_id(&id)?;
    Some((device, Some(id)))
}

#[cfg(not(windows))]
fn output_device() -> Option<(cpal::Device, Option<cpal::DeviceId>)> {
    Some((cpal::default_host().default_output_device()?, None))
}

fn default_device_id() -> Option<cpal::DeviceId> {
    cpal::default_host().default_output_device()?.id().ok()
}

fn open_output(
    font: &Arc<SoundFont>,
    silent: Arc<Vec<bool>>,
    status: &Arc<PlaybackStatus>,
) -> Result<Output, String> {
    let (device, id) = output_device().ok_or("No audio output device was found")?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("Could not use the audio output device: {e}"))?;

    status.device_lost.store(false, Ordering::Release);
    let sample_rate = config.sample_rate();
    let synth = new_synth(font, sample_rate)?;
    let (retire, retired) = rtrb::RingBuffer::new(64);
    let player = Player::new(synth, retire, silent, sample_rate, Arc::clone(status));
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
        _stream: Some(stream),
        device: id,
        session: 0,
        player: producer,
        retired,
        sample_rate,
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
    use crate::mixer::channel_setups;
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
                ..Default::default()
            }));
        }
        score
    }

    fn player() -> Player {
        player_with(&[Sound::Program(0)])
    }

    fn synth_with(sounds: &[Sound]) -> Box<Synthesizer> {
        let font = unpack(&Bank::bundled(), &sounds.iter().copied().collect()).expect("font");
        new_synth(&font, RATE).expect("synth")
    }

    fn player_with(sounds: &[Sound]) -> Player {
        let (retire, _) = rtrb::RingBuffer::new(4);
        Player::new(synth_with(sounds), retire, Arc::default(), RATE, Arc::default())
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
    fn the_volume_changes_while_playing() {
        let level = |percent: u8| {
            let mut p = player();
            play(&mut p, &score(&[0, 0]), 0.0);
            render(&mut p, 0.1);
            p.status.set_volume(percent);
            rms(&render(&mut p, 0.4)[4800..])
        };
        let full = level(100);
        assert!((level(50) / full - 0.25).abs() < 0.01);
        assert!(level(0) < full / 1000.0);
    }

    #[test]
    fn the_speed_changes_while_playing() {
        let mut p = player();
        let status = Arc::clone(&p.status);
        play(&mut p, &score(&[0, -2, 3]), 0.0); // B4 G4 E5, half a second each when as written
        status.set_speed(0.5);
        let slow = render(&mut p, 1.5);
        assert_eq!(loudest_key(&slow[36_000..45_600]), 71);
        assert_eq!(loudest_key(&slow[52_800..]), 67);
        assert!((status.seconds().unwrap() - 0.75).abs() < 1e-3);

        status.set_speed(2.0);
        let fast = render(&mut p, 0.35);
        assert_eq!(loudest_key(&fast[8_400..]), 76);
        assert!((status.seconds().unwrap() - 1.45).abs() < 1e-3);
        render(&mut p, 0.05);
        assert_eq!(status.seconds(), None);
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

    /// An output without a device. What is sent to it can't be heard, only counted.
    fn open_nothing(
        _: &Arc<SoundFont>,
        _: Arc<Vec<bool>>,
        status: &Arc<PlaybackStatus>,
    ) -> Result<Output, String> {
        status.device_lost.store(false, Ordering::Release);
        Ok(Output {
            _stream: None,
            device: None,
            session: 0,
            player: rtrb::RingBuffer::new(64).0,
            retired: rtrb::RingBuffer::new(64).1,
            sample_rate: RATE,
        })
    }

    fn playing_controller() -> Controller {
        let status = Arc::new(PlaybackStatus::default());
        let mut controller = Controller::new(Sounds::load(None), status, open_nothing);
        let timeline = Arc::new(build_timeline(&score(&[0, 1, 2, 3])));
        controller.play(timeline, 0.5).expect("plays");
        controller.status.position.store(pack(1, 1.25), Ordering::Release);
        controller
    }

    fn lose_device(controller: &Controller) {
        controller.status.device_lost.store(true, Ordering::Release);
    }

    #[test]
    fn carries_on_where_it_was_on_another_device() {
        let mut controller = playing_controller();
        lose_device(&controller);
        assert_eq!(controller.status.seconds(), Some(1.25));
        // Other requests may open the new device first.
        controller.handle(Control::Prepare(controller.score_channels.clone()));
        assert_eq!(controller.output.as_ref().unwrap().session, 0);
        controller.follow_device();
        assert_eq!(controller.output.as_ref().unwrap().session, 1);
        assert_eq!(controller.status.seconds(), Some(1.25));
    }

    #[test]
    fn waits_for_another_device_and_then_gives_up() {
        let mut controller = playing_controller();
        lose_device(&controller);
        controller.open = |_, _, _| Err("none".into());
        controller.follow_device();
        controller.handle(Control::SetSilent(Vec::new()));
        assert_eq!(controller.status.seconds(), Some(1.25));
        controller.open = open_nothing;
        controller.follow_device();
        assert_eq!(controller.output.as_ref().unwrap().session, 1);

        lose_device(&controller);
        controller.open = |_, _, _| Err("none".into());
        for _ in 0..DEVICE_ATTEMPTS {
            controller.follow_device();
        }
        assert_eq!(controller.status.seconds(), None);
    }

    #[test]
    fn stays_stopped_when_the_device_changes() {
        let mut controller = playing_controller();
        controller.handle(Control::Stop);
        lose_device(&controller);
        controller.follow_device();
        assert_eq!(controller.status.seconds(), None);
        assert!(controller.status.device_lost.load(Ordering::Acquire));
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
        let missing = Sounds::load(Some(&path));
        let sf2 = Bank::bundled().sf2_with(&BTreeSet::from([Sound::Program(73)]));
        std::fs::write(&path, sf2.unwrap()).unwrap();
        let valid = Sounds::load(Some(&path));
        std::fs::write(&path, b"not a soundfont").unwrap();
        let broken = Sounds::load(Some(&path));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(missing, Ok(Sounds::Bundled { .. })));
        assert!(matches!(valid, Ok(Sounds::Custom(_))));
        assert!(broken.err().unwrap().contains("Could not read the SoundFont"));
    }

    #[test]
    fn sounds_are_unpacked_when_a_score_needs_them() {
        let mut sounds = Sounds::load(None).unwrap();
        let setup = |program| {
            let mut score = score(&[]);
            score.staves[0].instrument.program = program;
            channel_setups(&score)[0]
        };
        assert!(!sounds.require(&[setup(0)]).unwrap());
        assert!(sounds.require(&[setup(56)]).unwrap());
        assert!(!sounds.require(&[setup(0), setup(56)]).unwrap()); // the piano was kept
        for program in 57..80 {
            sounds.require(&[setup(56), setup(program)]).unwrap();
        }
        let Sounds::Bundled { unpacked, .. } = &sounds else {
            panic!("bundled sounds expected")
        };
        assert!(unpacked.len() <= KEPT_SOUNDS && unpacked.contains(&Sound::Program(56)));
    }

    #[test]
    fn muted_staves_are_not_heard_even_when_muted_while_playing() {
        let mut p = player();
        p.handle(PlayerCommand::SetSilent(Arc::new(vec![true])));
        play(&mut p, &score(&[0, 0, 0, 0]), 0.0);
        assert!(rms(&render(&mut p, 0.4)) < 1e-4);
        p.handle(PlayerCommand::SetSilent(Arc::new(vec![false])));
        render(&mut p, 0.2); // unmuting takes effect from the next note
        let heard = rms(&render(&mut p, 0.3));
        assert!(heard > 0.02, "{heard}");
        p.handle(PlayerCommand::SetSilent(Arc::new(vec![true])));
        render(&mut p, 0.6);
        assert!(rms(&render(&mut p, 0.2)) < heard * 0.1);
    }

    #[test]
    fn instruments_can_change_while_playing() {
        let mut p = player();
        play(&mut p, &score(&[0, 0, 0, 0]), 0.0);
        render(&mut p, 0.3);
        let mut flute = score(&[]);
        flute.staves[0].instrument.program = 73;
        p.handle(PlayerCommand::SetSynth(synth_with(&[
            Sound::Program(0),
            Sound::Program(73),
        ])));
        p.handle(PlayerCommand::SetChannel(channel_setups(&flute)[0]));
        render(&mut p, 0.4);
        let audio = render(&mut p, 0.25);
        assert_eq!(loudest_key(&audio), 71);
        assert!(rms(&audio) > 0.01);
        // The position carries on through the change.
        assert!((p.status.seconds().unwrap() - 0.95).abs() < 1e-3);
    }

    /// Renders a scale on several instruments to WAV files to listen to:
    /// `KC_SAMPLE_DIR=/tmp/out cargo test write_sound_samples -- --ignored`
    #[test]
    #[ignore]
    fn write_sound_samples() {
        let dir = PathBuf::from(std::env::var("KC_SAMPLE_DIR").expect("KC_SAMPLE_DIR"));
        for program in [0u8, 24, 40, 42, 48, 52, 56, 60, 65, 68, 71, 73] {
            let mut s = score(&[-6, -5, -4, -3, -2, -1, 0, 1]);
            s.staves[0].instrument.program = program;
            let mut p = player_with(&[Sound::Program(program)]);
            play(&mut p, &s, 0.0);
            let audio = render(&mut p, 5.0);
            println!("program {program}: level {:.3}", rms(&audio));
            let mut wav = Vec::new();
            let bytes = audio.len() as u32 * 2;
            wav.extend(b"RIFF".iter().chain(&(36 + bytes).to_le_bytes()).chain(b"WAVEfmt "));
            wav.extend([16, 0, 0, 0, 1, 0, 1, 0]);
            wav.extend(RATE.to_le_bytes().iter().chain(&(RATE * 2).to_le_bytes()));
            wav.extend([2, 0, 16, 0]);
            wav.extend(b"data".iter().chain(&bytes.to_le_bytes()));
            for v in audio {
                wav.extend(((v * 32767.0) as i16).to_le_bytes());
            }
            std::fs::write(dir.join(format!("program-{program}.wav")), wav).unwrap();
        }
    }

    #[test]
    fn loud_chords_do_not_clip() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert!(soft_limit(4.0) <= 1.0 && soft_limit(-4.0) >= -1.0);
    }
}
