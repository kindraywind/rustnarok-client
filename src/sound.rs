//! Sound: each map's background music (`BGM\<n>.mp3` in the client's folder, as data.grf's mp3nametable.txt names
//! it) and the effects in data.grf (`data\wav\`), decoded with symphonia and mixed into the default output with cpal.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rustnarok_client::grf::Grf;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Decoded sound: interleaved 16-bit stereo at its own rate (the mixer resamples as it plays, which keeps a song
/// a third the size of float samples at the output's rate).
struct Sound {
    samples: Vec<i16>,
    rate: u32,
}

type Samples = Arc<Sound>;

/// How many effects play at once; past that a new one isn't played.
const MOST_EFFECTS: usize = 16;
/// The loudest a volume goes (as /bv and /v take it).
pub const MAX_VOLUME: u8 = 127;

/// The player's sound settings: music and effects each on or off, with a volume of 0 to `MAX_VOLUME`; kept with the
/// other settings (`settings_path`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub on: [bool; 2],
    pub volume: [u8; 2],
    /// /tingonly: of the effects only the chat room's entry sound plays (not saved; /sound on ends it).
    pub ting_only: bool,
}

/// A first run: music on at 100, effects on at 64.
impl Default for Settings {
    fn default() -> Self {
        Self { on: [true; 2], volume: [100, 64], ting_only: false }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        crate::settings_path("sound")
    }

    pub fn load() -> Self {
        let text = Self::path().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
        let numbers: Vec<u8> = text.split_whitespace().filter_map(|number| number.parse().ok()).collect();
        match numbers[..] {
            [music_on, music, effects_on, effects] => {
                Self { on: [music_on != 0, effects_on != 0], volume: [music, effects].map(|volume| volume.min(MAX_VOLUME)), ting_only: false }
            }
            _ => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let text = format!("{} {} {} {}", u8::from(self.on[0]), self.volume[0], u8::from(self.on[1]), self.volume[1]);
        let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, text));
    }

    /// The gains of music and effects.
    fn gains(&self) -> [f32; 2] {
        [0, 1].map(|kind| if self.on[kind] { f32::from(self.volume[kind]) / f32::from(MAX_VOLUME) } else { 0.0 })
    }

    /// The chat's sound commands: /bgm and /sound (and their Korean names, typed or in Korean letters on an English
    /// keyboard) turn music or effects on and off, /bv and /v (0 to 127) set their volumes, /tingonly flips
    /// `ting_only`. None for any other text; otherwise the message (by number) to show, if any.
    // ponytail: /bv and /v aren't the game's; they stay until the Game Settings sound rows (#326) set the volumes.
    pub fn command(&mut self, text: &str) -> Option<Option<usize>> {
        let (command, value) = text.split_once(' ').map_or((text, None), |(command, value)| (command, Some(value.trim())));
        if command == "/tingonly" {
            self.ting_only = !self.ting_only;
            // "Chat room entry sound [ON]" / "[OFF]".
            return Some(Some(if self.ting_only { 1498 } else { 1499 }));
        }
        let kind = match command {
            "/bgm" | "/음악" | "/dmadkr" | "/ㅠ흐" | "/bv" => 0,
            "/sound" | "/효과음" | "/gyrhkdma" | "/v" => 1,
            _ => return None,
        };
        if command == "/bv" || command == "/v" {
            if let Some(volume) = value.and_then(|value| value.parse::<u32>().ok()) {
                self.volume[kind] = volume.min(u32::from(MAX_VOLUME)) as u8;
            }
            return Some(None);
        }
        self.on[kind] = !self.on[kind];
        // Effects on again end /tingonly.
        self.ting_only &= !(kind == 1 && self.on[1]);
        // "BGM On", "BGM Off", "Sound Effects On", "Sound Effects Off".
        Some(Some(match (kind, self.on[kind]) {
            (0, true) => 31,
            (0, false) => 32,
            (_, true) => 27,
            (_, false) => 28,
        }))
    }
}

struct Voice {
    sound: Samples,
    /// Where it's at, in its own frames, and how far one output frame moves that.
    at: f64,
    step: f64,
    volume: f32,
    music: bool,
}

struct Mixer {
    voices: Vec<Voice>,
    /// Music and effect volumes, 0 to 1.
    volumes: [f32; 2],
    /// The music wanted now: a file still decoding only starts if it's still wanted when done.
    music: Option<PathBuf>,
}

impl Mixer {
    /// Fills an output buffer of `channels` interleaved channels.
    fn mix(&mut self, data: &mut [f32], channels: usize) {
        data.fill(0.0);
        let volumes = self.volumes;
        for voice in &mut self.voices {
            let gain = voice.gain(volumes[0]) / 32_768.0;
            let (samples, frames) = (&voice.sound.samples, voice.sound.samples.len() / 2);
            for frame in data.chunks_mut(channels) {
                // Between two of its frames, linearly; music goes round, an effect stops at its end.
                let mut first = voice.at as usize;
                if first >= frames {
                    if !voice.music {
                        break;
                    }
                    voice.at = voice.at.fract();
                    first = 0;
                }
                let next = if voice.music { (first + 1) % frames } else { (first + 1).min(frames - 1) };
                let part = voice.at.fract() as f32;
                for (channel, out) in frame.iter_mut().take(2).enumerate() {
                    let (from, to) = (f32::from(samples[first * 2 + channel]), f32::from(samples[next * 2 + channel]));
                    *out += (from + (to - from) * part) * gain;
                }
                voice.at += voice.step;
            }
        }
        self.voices.retain(|voice| voice.music || (voice.at as usize) < voice.sound.samples.len() / 2);
        for sample in data {
            *sample = sample.clamp(-1.0, 1.0);
        }
    }
}

pub struct Audio {
    mixer: Arc<Mutex<Mixer>>,
    rate: u32,
    _stream: cpal::Stream,
    effects: HashMap<String, Option<Samples>>,
    /// Music is on (/bgm): while off, no song starts.
    music_on: bool,
    /// /tingonly: only the chat room's entry sound plays.
    ting_only: bool,
}

impl Audio {
    /// The default output device, or None when there's none (or `RUSTNAROK_CLIENT_SOUND=0`).
    pub fn new(settings: &Settings) -> Option<Self> {
        if std::env::var("RUSTNAROK_CLIENT_SOUND").is_ok_and(|sound| sound == "0") {
            return None;
        }
        let device = cpal::default_host().default_output_device()?;
        let config = device.default_output_config().ok()?;
        // ponytail: f32 output only, which is what Core Audio gives.
        if config.sample_format() != cpal::SampleFormat::F32 {
            return None;
        }
        let mixer = Arc::new(Mutex::new(Mixer { voices: Vec::new(), volumes: settings.gains(), music: None }));
        let (channels, rate) = (usize::from(config.channels()), config.sample_rate());
        let output = mixer.clone();
        let stream = device
            .build_output_stream(
                config.config(),
                move |data: &mut [f32], _| output.lock().unwrap().mix(data, channels),
                |error| eprintln!("sound: {error}"),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Self { mixer, rate, _stream: stream, effects: HashMap::new(), music_on: settings.on[0], ting_only: settings.ting_only })
    }

    /// New settings: the song's volume changes at once (playing effects keep theirs); music off stops the song and
    /// forgets it.
    pub fn set(&mut self, settings: &Settings) {
        self.mixer.lock().unwrap().volumes = settings.gains();
        self.music_on = settings.on[0];
        self.ting_only = settings.ting_only;
        if !self.music_on {
            self.play_music(None);
        }
    }

    /// Plays music from a file on a loop (decoding it on a thread), unless it's what plays already or music is off;
    /// None stops it.
    pub fn play_music(&mut self, path: Option<&Path>) {
        let path = wanted(path, self.music_on);
        let mut mixer = self.mixer.lock().unwrap();
        if mixer.music.as_deref() == path {
            return;
        }
        mixer.music = path.map(Path::to_owned);
        mixer.voices.retain(|voice| !voice.music);
        let Some(path) = path.map(Path::to_owned) else { return };
        let (mixer, rate) = (self.mixer.clone(), self.rate);
        std::thread::spawn(move || {
            let sound = std::fs::read(&path).ok().and_then(|bytes| decode(bytes, "mp3"));
            let mut mixer = mixer.lock().unwrap();
            if let Some(sound) = sound.filter(|_| mixer.music.as_ref() == Some(&path)) {
                mixer.voices.push(Voice::new(sound, rate, 1.0, true));
            }
        });
    }

    /// The music playing (or loading), as a path.
    pub fn music(&self) -> Option<PathBuf> {
        self.mixer.lock().unwrap().music.clone()
    }

    /// Plays an effect from data.grf (`data\wav\<name>`) at `volume`, 0 to 1.
    pub fn play(&mut self, grf: &Grf, name: &str, volume: f32) {
        if volume <= 0.0 {
            return;
        }
        let sound = self.effects.entry(name.to_lowercase()).or_insert_with(|| decode(grf.read(&format!("data\\wav\\{name}")).ok()?, "wav")).clone();
        self.start(name, sound, volume);
    }

    /// Plays a WAV file from disk (the BGM folder's) at `volume`, as `play` does one from data.grf.
    pub fn play_file(&mut self, path: &Path, volume: f32) {
        if volume <= 0.0 {
            return;
        }
        let name = path.to_string_lossy().into_owned();
        let sound = self.effects.entry(name.to_lowercase()).or_insert_with(|| decode(std::fs::read(path).ok()?, "wav")).clone();
        self.start(&name, sound, volume);
    }

    /// Mixes in an effect that `play` or `play_file` decoded (none when it couldn't be).
    fn start(&mut self, name: &str, sound: Option<Samples>, volume: f32) {
        let Some(sound) = sound.filter(|_| plays(self.ting_only, name)) else { return };
        let mut mixer = self.mixer.lock().unwrap();
        // An effect keeps the effects' volume it starts with: /sound and a volume change reach only those after it.
        let volume = volume * mixer.volumes[1];
        if volume <= 0.0 || mixer.voices.iter().filter(|voice| !voice.music).count() >= MOST_EFFECTS {
            return;
        }
        crate::control::sound_played(name);
        mixer.voices.push(Voice::new(sound, self.rate, volume, false));
    }
}

/// Whether an effect plays: while /tingonly is on, only the chat room's entry sound.
fn plays(ting_only: bool, name: &str) -> bool {
    !ting_only || name == crate::BUTTON_SOUND
}

/// The song to play: none while music is off.
fn wanted(path: Option<&Path>, music_on: bool) -> Option<&Path> {
    path.filter(|_| music_on)
}

impl Voice {
    fn new(sound: Samples, rate: u32, volume: f32, music: bool) -> Self {
        let step = f64::from(sound.rate) / f64::from(rate);
        Self { sound, at: 0.0, step, volume, music }
    }

    /// Its gain now: the song follows the music volume; an effect keeps what it started with.
    fn gain(&self, music: f32) -> f32 {
        if self.music { self.volume * music } else { self.volume }
    }
}

/// Decodes a WAV or MP3.
fn decode(bytes: Vec<u8>, extension: &str) -> Option<Samples> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(extension);
    let mut format = symphonia::default::get_probe().probe(&hint, source, FormatOptions::default(), MetadataOptions::default()).ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let params = track.codec_params.as_ref()?.audio()?;
    let (track_id, source_rate) = (track.id, params.sample_rate?);
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).ok()?;
    let mut samples = Vec::with_capacity(track.num_frames.unwrap_or(0) as usize * 2);
    let mut buffer = Vec::<i16>::new();
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != track_id {
            continue;
        }
        let Ok(decoded) = decoder.decode(&packet) else { continue };
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut buffer);
        for frame in buffer.chunks_exact(channels) {
            samples.extend([frame[0], frame[channels.min(2) - 1]]);
        }
    }
    (samples.len() >= 4).then(|| Arc::new(Sound { samples, rate: source_rate }))
}

/// The music each map plays (lowercase map name without extension → file), from data.grf's mp3nametable.txt
/// (`prontera.rsw#bgm\\08.mp3#`).
pub fn music_table(grf: &Grf) -> HashMap<String, String> {
    let Ok(bytes) = grf.read("data\\mp3nametable.txt") else { return HashMap::new() };
    let text = encoding_rs::EUC_KR.decode(&bytes).0;
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('#');
            let map = fields.next()?.trim().to_lowercase();
            let file = fields.next()?.trim().replace("\\\\", "\\");
            (!map.starts_with("//") && !file.is_empty()).then(|| (map.trim_end_matches(".rsw").to_owned(), file))
        })
        .collect()
}

/// Where a music file named in mp3nametable.txt (`bgm\08.mp3`) is: `RUSTNAROK_CLIENT_BGM` (a folder) or `BGM` beside the client.
pub fn music_path(file: &str) -> PathBuf {
    let folder = std::env::var("RUSTNAROK_CLIENT_BGM").unwrap_or_else(|_| "BGM".into());
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    // Scripts may leave the extension off (rathena's playBGM "99").
    let name = if name.contains('.') { name.to_owned() } else { format!("{name}.mp3") };
    Path::new(&folder).join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_and_resamples() {
        let sound = |samples: Vec<i16>| Arc::new(Sound { samples, rate: 1 });
        // An effect at the half volume it started with.
        let voice = Voice::new(sound(vec![16_384, -16_384, 24_576, 8_192]), 1, 0.5, false);
        let mut mixer = Mixer { voices: vec![voice], volumes: [1.0, 0.5], music: None };
        let mut out = [0.0; 6];
        mixer.mix(&mut out, 2);
        assert_eq!(out, [0.25, -0.25, 0.375, 0.125, 0.0, 0.0]);
        assert!(mixer.voices.is_empty(), "a finished effect goes");
        // Twice the rate out: every other frame halfway between two.
        mixer.voices.push(Voice::new(sound(vec![0, 0, 16_384, 16_384]), 2, 1.0, true));
        let mut out = [0.0; 5];
        mixer.mix(&mut out, 1);
        assert_eq!(out, [0.0, 0.25, 0.5, 0.25, 0.0], "music goes round");
    }

    #[test]
    fn names_music_files() {
        let name = |file: &str| music_path(file).file_name().map(|name| name.to_string_lossy().into_owned());
        assert_eq!(name("bgm\\01.mp3").as_deref(), Some("01.mp3"));
        assert_eq!(name("99").as_deref(), Some("99.mp3"));
    }

    #[test]
    fn takes_the_chats_sound_commands() {
        let mut settings = Settings::default();
        assert_eq!(settings, Settings { on: [true; 2], volume: [100, 64], ting_only: false });
        // "BGM Off", "BGM On", ... by any of its names.
        for (name, shown) in [("/bgm", 32), ("/음악", 31), ("/dmadkr", 32), ("/ㅠ흐", 31)] {
            assert_eq!(settings.command(name), Some(Some(shown)));
        }
        for (name, shown) in [("/sound", 28), ("/효과음", 27), ("/gyrhkdma", 28)] {
            assert_eq!(settings.command(name), Some(Some(shown)));
        }
        assert_eq!(settings.command("/music"), None, "not a game command");
        assert_eq!(settings.command("/v 300"), Some(None));
        assert_eq!(settings.command("/bv x"), Some(None));
        assert_eq!(settings.command("/sit"), None);
        assert_eq!(settings, Settings { on: [true, false], volume: [100, MAX_VOLUME], ting_only: false });
        // /tingonly flips (its lines 1498 / 1499); /sound on ends it, /sound off doesn't.
        assert_eq!(settings.command("/tingonly"), Some(Some(1498)));
        assert!(plays(true, crate::BUTTON_SOUND) && !plays(true, "_hit_sword.wav") && plays(false, "_hit_sword.wav"));
        assert_eq!((settings.command("/sound"), settings.ting_only), (Some(Some(27)), false));
        assert_eq!(settings.command("/tingonly"), Some(Some(1498)));
        assert_eq!((settings.command("/sound"), settings.ting_only), (Some(Some(28)), true));
        assert_eq!(settings.command("/tingonly"), Some(Some(1499)));
        assert_eq!(settings.gains(), [100.0 / 127.0, 0.0]);
        // While music is off no song starts.
        let song = Path::new("BGM/08.mp3");
        assert_eq!((wanted(Some(song), true), wanted(Some(song), false)), (Some(song), None));
    }

    #[test]
    fn keeps_an_effects_start_gain_while_the_song_follows() {
        let sound = Arc::new(Sound { samples: vec![0; 4], rate: 1 });
        let effect = Voice::new(sound.clone(), 1, 0.5, false);
        let song = Voice::new(sound, 1, 1.0, true);
        assert_eq!([effect.gain(0.2), effect.gain(1.0)], [0.5, 0.5]);
        assert_eq!([song.gain(0.2), song.gain(1.0)], [0.2, 1.0]);
    }

    /// Needs the official data.grf, at `RUSTNAROK_CLIENT_GRF` or `./data.grf` (and the music in `BGM`, if it's there).
    #[test]
    fn decodes_the_clients_sounds() {
        let Some(grf) = Grf::for_tests() else { return };
        let attack = decode(grf.read("data\\wav\\poring_attack.wav").unwrap(), "wav").unwrap();
        assert!(attack.samples.len() > 2_000, "{}", attack.samples.len());
        let music = music_table(&grf);
        assert_eq!(music.get("prontera").map(String::as_str), Some("bgm\\08.mp3"));
        let path = music_path(&music["prontera"]);
        if let Ok(bytes) = std::fs::read(&path) {
            let theme = decode(bytes, "mp3").unwrap();
            assert!(theme.samples.len() > theme.rate as usize * 2 * 30, "{path:?} lasts over 30 s");
        }
    }
}
