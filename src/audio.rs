use cpal::traits::*;
use std::{
    collections::VecDeque,
    f32::consts::{FRAC_PI_2, TAU},
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
    meta::MetadataOptions, probe::Hint,
};

const SR: u32 = 44100;

// ───────────────────────── Sample / çözme / BPM ─────────────────────────

/// Bellekte, stereo interleaved f32 ses verisi.
#[derive(Clone)]
pub struct Sample {
    pub name: String,
    pub data: Arc<Vec<f32>>,
    pub rate: u32,
    pub peaks: Vec<f32>,
    pub bpm: f32,
    pub grid: f64,
    /// Sondaki sessizlik hariç son kare
    pub end: usize,
}

impl Sample {
    pub fn from_data(name: &str, data: Vec<f32>, rate: u32) -> Self {
        const N: usize = 2048;
        let per = ((data.len() / 2) / N).max(1);
        let peaks = data.chunks(per * 2).map(|c| c.iter().fold(0.0f32, |m, v| m.max(v.abs()))).collect();
        let end = data.iter().rposition(|v| v.abs() > 0.02).map(|i| i / 2 + 1).unwrap_or(data.len() / 2);
        Self { end, name: name.to_string(), data: Arc::new(data), rate, peaks, bpm: 0.0, grid: 0.0 }
    }
    pub fn frames(&self) -> usize {
        self.data.len() / 2
    }
    pub fn secs(&self) -> f64 {
        self.frames() as f64 / self.rate as f64
    }
}

/// Basit onset-otokorelasyon BPM tespiti. (bpm, ilk vuruş saniyesi)
pub fn detect_bpm(s: &Sample) -> (f32, f64) {
    const HOP: usize = 256;
    let sr = s.rate as f64;
    let n = (s.frames() / HOP).min((90.0 * sr / HOP as f64) as usize);
    if n < 400 {
        return (0.0, 0.0);
    }
    let mut env = vec![0f32; n];
    for i in 0..n {
        let mut e = 0.0;
        for j in 0..HOP {
            let k = (i * HOP + j) * 2;
            e += s.data[k].abs() + s.data[k + 1].abs();
        }
        env[i] = e / HOP as f32;
    }
    let mut flux = vec![0f32; n];
    for i in 1..n {
        flux[i] = (env[i] - env[i - 1]).max(0.0);
    }
    let at = |x: f64| -> f32 {
        let i = x as usize;
        if i + 1 >= n { 0.0 } else { let f = (x - i as f64) as f32; flux[i] * (1.0 - f) + flux[i + 1] * f }
    };
    // Vuruş periyodu skoru: 1x, 2x, 4x gecikme + 120 BPM çevresine hafif öncelik
    let mut best = (0.0f32, 120.0f32);
    let mut bpm = 70.0f32;
    while bpm <= 180.0 {
        let lag = 60.0 * sr / HOP as f64 / bpm as f64;
        let mut sc = 0.0f32;
        for i in 0..n {
            let a = flux[i];
            if a > 0.0 {
                sc += a * (0.6 * at(i as f64 + lag) + 0.8 * at(i as f64 + 2.0 * lag) + 1.2 * at(i as f64 + 4.0 * lag) + at(i as f64 + 8.0 * lag));
            }
        }
        let prior = (-0.5 * ((bpm / 110.0).ln() / 0.6).powi(2)).exp();
        sc *= prior;
        if sc > best.0 {
            best = (sc, bpm);
        }
        bpm += 0.25;
    }
    let n10 = n.min((10.0 * sr / HOP as f64) as usize);
    let mx = flux[..n10].iter().cloned().fold(0.0, f32::max);
    let first = flux[..n10].iter().position(|&v| v > mx * 0.5).unwrap_or(0);
    (best.1, first as f64 * HOP as f64 / sr)
}

pub fn decode(path: &Path) -> Result<Sample, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format.default_track().ok_or("ses izi bulunamadı")?.clone();
    let rate = track.codec_params.sample_rate.ok_or("örnekleme hızı yok")?;
    let mut dec = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut out: Vec<f32> = Vec::new();
    while let Ok(pkt) = format.next_packet() {
        if pkt.track_id() != track.id {
            continue;
        }
        let Ok(buf) = dec.decode(&pkt) else { continue };
        let spec = *buf.spec();
        let ch = spec.channels.count().max(1);
        let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        sb.copy_interleaved_ref(buf);
        for f in sb.samples().chunks(ch) {
            out.push(f[0]);
            out.push(if ch > 1 { f[1] } else { f[0] });
        }
    }
    if out.is_empty() {
        return Err("dosya çözülemedi veya boş".into());
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut s = Sample::from_data(&name, out, rate);
    if s.secs() > 8.0 {
        let (b, g) = detect_bpm(&s);
        s.bpm = b;
        s.grid = g;
    }
    Ok(s)
}

/// M3U / M3U8 playlist dosyasındaki şarkı yollarını sırayla döndürür.
pub fn parse_m3u(path: &Path) -> Vec<PathBuf> {
    let base = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let txt = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).to_string();
    txt.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let p = PathBuf::from(l);
            if p.is_absolute() { p } else { base.join(p) }
        })
        .collect()
}

pub fn is_playlist(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("m3u") | Some("m3u8")
    )
}

pub fn is_audio(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("mp3") | Some("wav") | Some("flac") | Some("ogg") | Some("m4a") | Some("aac")
    )
}

// ───────────────────────── Dahili ses kütüphanesi (sentez) ─────────────────────────

pub struct Lib {
    pub drums: Vec<Sample>,
    pub fx: Vec<Sample>,
}

struct Rng(u32);
impl Rng {
    fn n(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn mk(name: &str, len: f32, mut f: impl FnMut(f32) -> f32) -> Sample {
    let n = (len * SR as f32) as usize;
    let fade = (0.006 * SR as f32) as usize;
    let mut d = Vec::with_capacity(n * 2);
    for i in 0..n {
        let t = i as f32 / SR as f32;
        let mut v = f(t);
        if n - i < fade {
            v *= (n - i) as f32 / fade as f32;
        }
        d.push(v);
        d.push(v);
    }
    Sample::from_data(name, d, SR)
}

/// Sıra: Kick, Snare, Clap, Hat, Open Hat, 808, Perc, Stab (pad satırlarıyla aynı)
pub fn build_lib() -> Lib {
    let sr = SR as f32;
    let kick = {
        let mut ph = 0.0f32;
        mk("Kick", 0.5, move |t| {
            ph += TAU * (42.0 + 110.0 * (-t * 32.0).exp()) / sr;
            (ph.sin() * (-t * 6.5).exp() * 1.5).tanh()
        })
    };
    let snare = {
        let (mut r, mut ph) = (Rng(7), 0.0f32);
        mk("Snare", 0.3, move |t| {
            ph += TAU * 185.0 / sr;
            ph.sin() * (-t * 22.0).exp() * 0.5 + r.n() * (-t * 16.0).exp() * 0.7
        })
    };
    let clap = {
        let mut r = Rng(99);
        mk("Clap", 0.35, move |t| {
            let g = if t < 0.035 { if t % 0.011 < 0.006 { 1.0 } else { 0.35 } } else { 1.0 };
            r.n() * g * (-t * 14.0).exp() * 0.8
        })
    };
    let hat = {
        let (mut r, mut prev) = (Rng(31), 0.0f32);
        mk("Hat", 0.08, move |t| {
            let n = r.n();
            let o = (n - prev) * 0.75;
            prev = n;
            o * (-t * 60.0).exp()
        })
    };
    let ohat = {
        let (mut r, mut prev) = (Rng(57), 0.0f32);
        mk("Open Hat", 0.4, move |t| {
            let n = r.n();
            let o = (n - prev) * 0.6;
            prev = n;
            o * (-t * 9.0).exp()
        })
    };
    let b808 = {
        let mut ph = 0.0f32;
        mk("808", 1.1, move |t| {
            ph += TAU * (38.0 + 40.0 * (-t * 18.0).exp()) / sr;
            (ph.sin() * 1.6).tanh() * (-t * 2.8).exp() * 0.9
        })
    };
    let perc = {
        let mut ph = 0.0f32;
        mk("Perc", 0.2, move |t| {
            ph += TAU * 900.0 * (1.0 + 0.3 * (-t * 40.0).exp()) / sr;
            ph.sin() * (-t * 30.0).exp() * 0.6
        })
    };
    let stab = chord("Stab", 220.0, 0.6);
    Lib { drums: vec![kick, snare, clap, hat, ohat, b808, perc, stab], fx: build_fx() }
}

/// Faz biriktiren osilatör: freq(t) ve genlik(t) ile ses üretir.
fn tone(name: &str, len: f32, freq: impl Fn(f32) -> f32, amp: impl Fn(f32) -> f32) -> Sample {
    let mut ph = 0.0f32;
    mk(name, len, move |t| {
        ph = (ph + freq(t) / SR as f32).fract();
        (TAU * ph).sin() * amp(t)
    })
}

/// Süzülmüş gürültü: cut(t) 0..1 alçak geçiren katsayısı.
fn noise(name: &str, len: f32, seed: u32, cut: impl Fn(f32) -> f32, amp: impl Fn(f32) -> f32) -> Sample {
    let (mut r, mut y) = (Rng(seed), 0.0f32);
    mk(name, len, move |t| {
        y += cut(t) * (r.n() - y);
        y * amp(t)
    })
}

fn build_fx() -> Vec<Sample> {
    let dec = |k: f32| move |t: f32| (-t * k).exp() * 0.7;
    let mut horn = [0.0f32; 3];
    let mut r = Rng(5);
    vec![
        noise("Riser", 2.0, 11, |t| 0.01 + 0.2 * t * t, |t| t * 0.45),
        noise("Sweep Down", 1.8, 13, |t| 0.5 * (-t * 2.5).exp() + 0.01, dec(1.2)),
        tone("Siren", 1.6, |t| 800.0 + 350.0 * (TAU * 2.0 * t).sin(), |_| 0.35),
        mk("Air Horn", 0.8, move |t| {
            let mut x = 0.0;
            for (p, f) in horn.iter_mut().zip([415.0, 523.0, 622.0]) {
                *p = (*p + f / SR as f32).fract();
                x += *p * 2.0 - 1.0;
            }
            (x * 0.6).tanh() * (t * 80.0).min(1.0) * 0.5
        }),
        tone("Laser", 0.35, |t| 120.0 + 2400.0 * (-t * 14.0).exp(), dec(7.0)),
        tone("Impact", 1.4, |t| 30.0 + 90.0 * (-t * 8.0).exp(), |t| (-t * 2.5).exp()),
        tone("Sub Drop", 1.8, |t| 30.0 + 140.0 * (-t * 2.0).exp(), dec(1.3)),
        tone("Tom", 0.4, |t| 110.0 + 70.0 * (-t * 20.0).exp(), dec(9.0)),
        tone("Rim", 0.06, |_| 1700.0, dec(70.0)),
        mk("Cowbell", 0.3, |t| (((TAU * 587.0 * t).sin().signum() + (TAU * 845.0 * t).sin().signum()) * 0.22) * (-t * 14.0).exp()),
        noise("Shaker", 0.12, 17, |_| 0.8, |t| (t * 60.0).min(1.0) * (-t * 35.0).exp() * 0.6),
        mk("Vinyl", 2.0, move |_| {
            let x = r.n();
            if x.abs() > 0.9994 { x * 0.5 } else { x * 0.012 }
        }),
    ]
}

fn chord(name: &str, f: f32, len: f32) -> Sample {
    let sr = SR as f32;
    let (mut ph, mut lp) = ([0.0f32; 3], 0.0f32);
    let ratios = [1.0, 1.189, 1.498];
    mk(name, len, move |t| {
        let mut x = 0.0;
        for k in 0..3 {
            ph[k] = (ph[k] + f * ratios[k] / sr).fract();
            x += ph[k] * 2.0 - 1.0;
        }
        lp += 0.18 * (x / 3.0 - lp);
        lp * (t * 400.0).min(1.0) * (-t * 6.0).exp() * 1.4
    })
}

fn bass(freq: f32, len: f32) -> Sample {
    let sr = SR as f32;
    let mut ph = 0.0f32;
    mk("bass", len, move |t| {
        ph += TAU * freq / sr;
        (ph.sin() + 0.35 * (2.0 * ph).sin()) * (-t * 4.0).exp() * (1.0 - (-t * 300.0).exp()) * 0.9
    })
}

fn mix_into(dst: &mut [f32], src: &Sample, frame: usize, gain: f32) {
    let st = frame * 2;
    for (k, v) in src.data.iter().enumerate() {
        if st + k >= dst.len() {
            break;
        }
        dst[st + k] += v * gain;
    }
}

pub fn parse_pat(s: &str) -> [bool; 16] {
    let mut a = [false; 16];
    for (i, c) in s.chars().take(16).enumerate() {
        a[i] = c == 'x';
    }
    a
}

/// Sıra: kick, snare, clap, hat, open hat, 808, perc, stab
pub const PRESETS: [(&str, f32, [&str; 8]); 12] = [
    ("House", 124.0, ["x...x...x...x...", "................", "....x.......x...", "x.x.x.x.x.x.x.x.", "..x...x...x...x.", "................", "...x..x....x..x.", "..x.....x.....x."]),
    ("Trap", 140.0, ["x.....x...x.....", "................", "........x.......", "xxxxxxxxxxxxxxxx", ".............x..", "x.....x...x.....", "...........x....", "................"]),
    ("Boom Bap", 92.0, ["x..x......x.....", "....x.......x...", "................", "x.x.x.x.x.x.x.x.", "..............x.", "x..x......x.....", "......x.........", "................"]),
    ("Techno", 130.0, ["x...x...x...x...", "................", "....x.......x...", "..x...x...x...x.", "......x.......x.", "................", "..x..x....x..x..", "................"]),
    ("Deep House", 120.0, ["x...x...x...x...", "................", "....x.......x...", "..x...x...x...xx", "..x...x...x...x.", "................", "................", "x.....x....x...."]),
    ("Drill", 142.0, ["x......x..x.....", "........x.......", "................", "x..x..x.x..x..x.", "................", "x......x..x...x.", "................", "................"]),
    ("DnB", 174.0, ["x.........x.....", "....x.......x...", "................", "x.x.x.x.x.x.x.x.", "................", "x.........x.....", "................", "................"]),
    ("Reggaeton", 95.0, ["x...x...x...x...", "...x..x....x..x.", "................", "x.x.x.x.x.x.x.x.", "................", "x...x...x...x...", "................", "................"]),
    ("Lo-Fi", 80.0, ["x......x.x......", "................", "....x.......x...", "x.x.x.x.x.x.x.x.", "...............x", "................", "................", "x.......x......."]),
    ("Afrobeat", 105.0, ["x.....x...x.....", "................", "....x.......x...", "xxxxxxxxxxxxxxxx", "................", "................", "x..x..x...x.x...", "................"]),
    ("Synthwave", 110.0, ["x...x...x...x...", "....x.......x...", "................", "x.x.x.x.x.x.x.x.", "................", "x.x.x.x.x.x.x.x.", "................", "x..x............"]),
    ("Dubstep", 140.0, ["x.........x.....", "........x.......", "........x.......", "x.x.x.x.x.x.x.x.", "................", "x.....x...x..x..", "................", "................"]),
];

#[allow(clippy::too_many_arguments)]
fn render_track(name: &str, bpm: f32, bars: usize, pat: &[&str; 8], bass_pat: &str, chord_pat: &str, roots: &[f32], drums: &[Sample]) -> Sample {
    let sr = SR as f64;
    let step = 60.0 / bpm as f64 / 4.0 * sr;
    let total = (bars * 16) as f64 * step;
    let mut dst = vec![0f32; (total as usize + SR as usize) * 2];
    let pats: Vec<[bool; 16]> = pat.iter().map(|s| parse_pat(s)).collect();
    let (bp, cp) = (parse_pat(bass_pat), parse_pat(chord_pat));
    for bar in 0..bars {
        let root = roots[bar % roots.len()];
        let bn = bass(root, (step * 3.0 / sr) as f32);
        let ch = chord("c", root * 4.0, 0.4);
        for s in 0..16 {
            let at = ((bar * 16 + s) as f64 * step) as usize;
            for &p in &[0usize, 1, 2, 3, 4, 6] {
                if pats[p][s] {
                    mix_into(&mut dst, &drums[p], at, 0.7);
                }
            }
            if bp[s] {
                mix_into(&mut dst, &bn, at, 0.8);
            }
            if cp[s] {
                mix_into(&mut dst, &ch, at, 0.3);
            }
        }
    }
    for v in dst.iter_mut() {
        *v = (*v * 0.9).tanh();
    }
    let mut s = Sample::from_data(name, dst, SR);
    s.bpm = bpm;
    s.grid = 0.0;
    s
}

/// DJ deck'leri için 3 hazır demo parça (16 ölçü).
pub fn build_demos(drums: &[Sample]) -> Vec<Sample> {
    vec![
        render_track("Demo House 124", 124.0, 16, &PRESETS[0].2, "x.xx.xx.x.xx.xx.", "..x.....x.....x.", &[55.0, 43.65, 65.41, 49.0], drums),
        render_track("Demo Trap 140", 140.0, 16, &PRESETS[1].2, "x.....x...x.....", "........x.......", &[41.2, 41.2, 49.0, 36.71], drums),
        render_track("Demo Boom Bap 92", 92.0, 16, &PRESETS[2].2, "x..x......x.....", "x.......x.......", &[55.0, 49.0, 43.65, 41.2], drums),
    ]
}

// ───────────────────────── Motor ─────────────────────────

pub struct Clip {
    pub s: Sample,
    pub start_beat: f64,
    pub vol: f32,
    pub mute: bool,
    pub solo: bool,
    pub rate: f32,
    pub sync: bool,
    pub src_bpm: f32,
}

impl Clip {
    pub fn new(s: Sample) -> Self {
        let src_bpm = if s.bpm > 0.0 { s.bpm } else { 120.0 };
        Self { s, start_beat: 0.0, vol: 1.0, mute: false, solo: false, rate: 1.0, sync: false, src_bpm }
    }
    pub fn eff_rate(&self, bpm: f32) -> f32 {
        if self.sync { bpm / self.src_bpm.max(1.0) } else { self.rate }
    }
}

pub struct Pad {
    pub s: Option<Sample>,
    pub vol: f32,
}

struct Voice {
    data: Arc<Vec<f32>>,
    rate: u32,
    pos: f64,
    gain: f32,
}

#[derive(Default)]
struct DeckState {
    lp1: [f32; 2],
    lp2: [f32; 2],
    f: [[f32; 2]; 2],
}

fn lp(st: &mut f32, x: f32, a: f32) -> f32 {
    *st += a * (x - *st);
    *st
}

pub struct Deck {
    pub s: Option<Sample>,
    pub playing: bool,
    pub pos: f64,
    pub vol: f32,
    pub tempo: f32,
    pub bpm: f32,
    pub grid: f64,
    pub cue_main: f64,
    pub cues: [Option<f64>; 4],
    pub loop_on: bool,
    pub loop_in: f64,
    pub loop_out: f64,
    pub eq: [f32; 3],
    pub filter: f32,
    st: DeckState,
}

impl Deck {
    pub fn new() -> Self {
        Self {
            s: None, playing: false, pos: 0.0, vol: 1.0, tempo: 1.0, bpm: 120.0, grid: 0.0, cue_main: 0.0,
            cues: [None; 4], loop_on: false, loop_in: 0.0, loop_out: 0.0, eq: [1.0; 3], filter: 0.0, st: DeckState::default(),
        }
    }
    pub fn load(&mut self, s: Sample) {
        self.bpm = if s.bpm > 0.0 { s.bpm } else { 120.0 };
        self.grid = s.grid;
        self.pos = s.grid * s.rate as f64;
        self.cue_main = self.pos;
        self.cues = [None; 4];
        self.loop_on = false;
        self.tempo = 1.0;
        self.playing = false;
        self.s = Some(s);
    }
    pub fn eff_bpm(&self) -> f32 {
        if self.s.is_some() { self.bpm * self.tempo } else { 0.0 }
    }
    pub fn beat_frames(&self) -> f64 {
        self.s.as_ref().map(|s| 60.0 / self.bpm as f64 * s.rate as f64).unwrap_or(1.0)
    }
    pub fn snap(&self, pos: f64) -> f64 {
        let Some(s) = &self.s else { return pos };
        let bl = self.beat_frames();
        let off = self.grid * s.rate as f64;
        off + ((pos - off) / bl).round() * bl
    }
    pub fn set_loop(&mut self, beats: f64) {
        self.loop_in = self.snap(self.pos);
        self.loop_out = self.loop_in + beats * self.beat_frames();
        self.loop_on = true;
    }
    pub fn secs(&self) -> f64 {
        self.s.as_ref().map(|s| self.pos / s.rate as f64).unwrap_or(0.0)
    }

    fn frame(&mut self, out_rate: f64) -> (f32, f32) {
        let Some(s) = &self.s else { return (0.0, 0.0) };
        if !self.playing {
            return (0.0, 0.0);
        }
        let i = self.pos as usize;
        if i + 1 >= s.frames() {
            self.playing = false;
            return (0.0, 0.0);
        }
        let f = (self.pos - i as f64) as f32;
        let d = &s.data;
        let x = [d[i * 2] * (1.0 - f) + d[i * 2 + 2] * f, d[i * 2 + 1] * (1.0 - f) + d[i * 2 + 3] * f];
        let sr = out_rate as f32;
        let a1 = 1.0 - (-TAU * 250.0 / sr).exp();
        let a2 = 1.0 - (-TAU * 2500.0 / sr).exp();
        let fk = self.filter;
        let (fa, hp) = if fk.abs() < 0.03 {
            (0.0, false)
        } else if fk < 0.0 {
            (1.0 - (-TAU * 20000.0 * 0.01f32.powf(-fk) / sr).exp(), false)
        } else {
            (1.0 - (-TAU * 20.0 * 400.0f32.powf(fk) / sr).exp(), true)
        };
        let mut out = [0.0f32; 2];
        for ch in 0..2 {
            let lo = lp(&mut self.st.lp1[ch], x[ch], a1);
            let lm = lp(&mut self.st.lp2[ch], x[ch], a2);
            let mut y = lo * self.eq[0] + (lm - lo) * self.eq[1] + (x[ch] - lm) * self.eq[2];
            if fa > 0.0 {
                self.st.f[0][ch] += fa * (y - self.st.f[0][ch]);
                self.st.f[1][ch] += fa * (self.st.f[0][ch] - self.st.f[1][ch]);
                let l = self.st.f[1][ch];
                y = if hp { y - l } else { l };
            }
            out[ch] = y * self.vol;
        }
        self.pos += self.tempo as f64 * s.rate as f64 / out_rate;
        if self.loop_on && self.loop_out > self.loop_in && self.pos >= self.loop_out {
            self.pos -= self.loop_out - self.loop_in;
        }
        (out[0], out[1])
    }
}

/// Deck temposuna kilitli, döngüde çalan ses efekti.
pub struct LoopFx {
    pub s: Sample,
    pub on: bool,
    pub beats: f64,
    pub vol: f32,
    last: Option<i64>,
}

/// Süren otomatik geçiş: hedef deck ve ilerleme (0..1).
pub struct Transition {
    pub to: usize,
    pub p: f64,
    frames: f64,
}

/// Reverb (4 tarak filtresi) ve flanger için tamponlar.
struct Room {
    comb: [(Vec<(f32, f32)>, usize); 4],
    fl: Vec<(f32, f32)>,
    w: usize,
    lfo: f32,
}

impl Room {
    fn new() -> Self {
        Self { comb: [1557, 1867, 2251, 2687].map(|n| (vec![(0.0, 0.0); n], 0)), fl: vec![(0.0, 0.0); 2048], w: 0, lfo: 0.0 }
    }
    fn run(&mut self, mut l: f32, mut r: f32, rev: f32, flg: f32, sr: f32) -> (f32, f32) {
        self.lfo = (self.lfo + 0.25 / sr).fract();
        let d = (sr * (0.001 + 0.0035 * (0.5 + 0.5 * (TAU * self.lfo).sin()))) as usize;
        let n = self.fl.len();
        let (dl, dr) = self.fl[(self.w + n - d.min(n - 1)) % n];
        self.fl[self.w] = (l + dl * 0.5 * flg, r + dr * 0.5 * flg);
        self.w = (self.w + 1) % n;
        l += dl * flg;
        r += dr * flg;
        let (mut wl, mut wr) = (0.0, 0.0);
        for (buf, i) in self.comb.iter_mut() {
            let (a, b) = buf[*i];
            wl += a;
            wr += b;
            // kanallar çapraz beslenir: geniş stereo kuyruk
            buf[*i] = (l * rev + b * 0.8, r * rev + a * 0.8);
            *i = (*i + 1) % buf.len();
        }
        (l + wl * 0.22, r + wr * 0.22)
    }
}

pub struct Engine {
    pub reverb: f32,
    pub flanger: f32,
    room: Room,
    pub loops: Vec<LoopFx>,
    pub queue: VecDeque<Sample>,
    pub automix: bool,
    pub mix_beats: f64,
    pub mix_now: bool,
    pub trans: Option<Transition>,
    fx_clock: f64,
    last_beat: i64,
    pub clips: Vec<Clip>,
    pub pads: Vec<Pad>,
    pub steps: Vec<[bool; 16]>,
    pub decks: [Deck; 2],
    pub xfade: f32,
    pub fx_on: bool,
    pub fx_mix: f32,
    pub fx_fb: f32,
    pub fx_time: f32,
    pub playing: bool,
    /// Stüdyo zaman çizgisi konumu (beat)
    pub pos: f64,
    pub bpm: f32,
    pub master: f32,
    pub loop_on: bool,
    pub loop_beats: f64,
    pub out_rate: f64,
    pub peak: f32,
    last_step: i64,
    voices: Vec<Voice>,
    echo: Vec<(f32, f32)>,
    echo_w: usize,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            reverb: 0.0,
            flanger: 0.0,
            room: Room::new(),
            loops: vec![],
            queue: VecDeque::new(),
            automix: false,
            mix_beats: 16.0,
            mix_now: false,
            trans: None,
            fx_clock: 0.0,
            last_beat: 0,
            clips: vec![],
            pads: (0..8).map(|_| Pad { s: None, vol: 1.0 }).collect(),
            steps: vec![[false; 16]; 8],
            decks: [Deck::new(), Deck::new()],
            xfade: 0.5,
            fx_on: false,
            fx_mix: 0.4,
            fx_fb: 0.45,
            fx_time: 0.375,
            playing: false,
            pos: 0.0,
            bpm: 120.0,
            master: 0.8,
            loop_on: false,
            loop_beats: 16.0,
            out_rate: SR as f64,
            peak: 0.0,
            last_step: -1,
            voices: vec![],
            echo: vec![(0.0, 0.0); 192_000 * 2],
            echo_w: 0,
        }
    }

    fn push_voice(&mut self, s: &Sample, gain: f32) {
        if self.voices.len() < 64 {
            self.voices.push(Voice { data: s.data.clone(), rate: s.rate, pos: 0.0, gain });
        }
    }
    pub fn trigger(&mut self, n: usize) {
        if let Some(s) = self.pads[n].s.clone() {
            let g = self.pads[n].vol;
            self.push_voice(&s, g);
        }
    }
    pub fn audition(&mut self, s: &Sample) {
        self.push_voice(s, 1.0);
    }
    /// Hazır ritim desenini yükler; geçersiz indeks = temizle.
    pub fn preset(&mut self, i: usize) {
        for p in 0..8 {
            self.steps[p] = if i < PRESETS.len() { parse_pat(PRESETS[i].2[p]) } else { [false; 16] };
        }
        if i < PRESETS.len() {
            self.bpm = PRESETS[i].1;
        }
    }
    pub fn stop(&mut self) {
        self.playing = false;
        self.pos = 0.0;
        self.last_step = -1;
    }
    pub fn seek(&mut self, beat: f64) {
        self.pos = beat;
        self.last_step = -1;
    }
    pub fn cur_step(&self) -> i64 {
        if self.playing { self.last_step.rem_euclid(16) } else { -1 }
    }

    pub fn set_loops(&mut self, fx: &[Sample]) {
        let beats = |n: &str| match n { "Laser" | "Rim" | "Shaker" | "Cowbell" | "Tom" => 1.0, "Air Horn" => 2.0, "Riser" | "Siren" | "Vinyl" | "Sweep Down" => 4.0, _ => 8.0 };
        self.loops = fx.iter().map(|s| LoopFx { beats: beats(&s.name), s: s.clone(), on: false, vol: 0.7, last: None }).collect();
    }

    /// Çalan (crossfader'da baskın) deck.
    fn lead(&self) -> Option<usize> {
        let first = if self.xfade <= 0.5 { 0 } else { 1 };
        [first, 1 - first].into_iter().find(|&i| self.decks[i].playing && self.decks[i].s.is_some())
    }

    fn tick_fx(&mut self) {
        // Saat: çalan deck'in beat grid'i; deck yoksa stüdyo BPM'i
        self.fx_clock = match self.lead() {
            Some(i) => {
                let d = &self.decks[i];
                (d.pos - d.grid * d.s.as_ref().map_or(0.0, |s| s.rate as f64)) / d.beat_frames()
            }
            None => self.fx_clock + self.bpm as f64 / 60.0 / self.out_rate,
        };
        for k in 0..self.loops.len() {
            let l = &mut self.loops[k];
            if !l.on {
                l.last = None;
                continue;
            }
            let idx = (self.fx_clock / l.beats).floor() as i64;
            let prev = l.last.replace(idx);
            // açılınca bir sonraki sınırı bekle
            if prev.is_some_and(|p| p != idx) {
                let (s, v) = (l.s.clone(), l.vol);
                self.push_voice(&s, v);
            }
        }
    }

    fn tick_mix(&mut self) {
        if let Some(t) = &mut self.trans {
            let (to, from) = (t.to, 1 - t.to);
            if !self.decks[to].playing {
                return;
            }
            t.p = (t.p + 1.0 / t.frames).min(1.0);
            let p = t.p as f32;
            self.xfade = if to == 1 { p } else { 1.0 - p };
            // Bas takası: iki kick/bas üst üste binmesin
            let swap = ((p - 0.4) * 5.0).clamp(0.0, 1.0);
            self.decks[to].eq[0] = swap;
            self.decks[from].eq[0] = 1.0 - swap;
            if p >= 1.0 {
                self.decks[from].playing = false;
                self.decks[from].eq[0] = 1.0;
                self.trans = None;
            }
            return;
        }
        if !self.automix && !self.mix_now {
            return;
        }
        let Some(a) = self.lead() else { return };
        let d = &self.decks[a];
        let Some(s) = &d.s else { return };
        let beat = ((d.pos - d.grid * s.rate as f64) / d.beat_frames()).floor() as i64;
        let on_beat = beat != self.last_beat;
        self.last_beat = beat;
        let bpm = d.eff_bpm().max(40.0);
        let left = (s.end as f64 - d.pos) / s.rate as f64 / d.tempo as f64;
        let dur = self.mix_beats * 60.0 / bpm as f64;
        let due = self.mix_now || (!d.loop_on && left <= dur + 60.0 / bpm as f64);
        if !due || !on_beat {
            return;
        }
        let b = 1 - a;
        if let Some(next) = self.queue.pop_front() {
            self.decks[b].load(next);
        }
        self.mix_now = false;
        let n = &mut self.decks[b];
        let Some(ns) = &n.s else { return };
        // sırada parça yoksa, diğer deck'teki bitmemiş parçayı kullan
        if n.pos + ns.rate as f64 >= ns.end as f64 {
            n.pos = n.grid * ns.rate as f64;
        }
        // Tempo eşle (yarım / çift BPM dahil)
        let mut r = bpm / n.bpm.max(1.0);
        while r > 1.5 { r /= 2.0; }
        while r < 0.67 { r *= 2.0; }
        n.tempo = if (0.84..=1.16).contains(&r) { r } else { 1.0 };
        n.playing = true;
        n.eq[0] = 0.0;
        self.xfade = a as f32;
        let secs = dur.min(left.max(1.0));
        self.trans = Some(Transition { to: b, p: 0.0, frames: secs * self.out_rate });
    }

    /// Geçişi iptal et, EQ'yu geri getir.
    pub fn cancel_mix(&mut self) {
        if self.trans.take().is_some() {
            self.decks[0].eq[0] = 1.0;
            self.decks[1].eq[0] = 1.0;
        }
        self.mix_now = false;
    }

    pub fn frame_out(&mut self) -> (f32, f32) {
        let (mut l, mut r) = (0.0f32, 0.0f32);
        if self.playing {
            let bpm = self.bpm as f64;
            if self.loop_on && self.pos >= self.loop_beats {
                self.pos = 0.0;
                self.last_step = -1;
            }
            let any_solo = self.clips.iter().any(|c| c.solo);
            for c in &self.clips {
                if c.mute || (any_solo && !c.solo) {
                    continue;
                }
                let local = (self.pos - c.start_beat) * 60.0 / bpm;
                if local < 0.0 {
                    continue;
                }
                let idx = local * c.s.rate as f64 * c.eff_rate(self.bpm) as f64;
                let i = idx as usize;
                if i + 1 >= c.s.frames() {
                    continue;
                }
                let f = (idx - i as f64) as f32;
                let d = &c.s.data;
                l += (d[i * 2] * (1.0 - f) + d[i * 2 + 2] * f) * c.vol;
                r += (d[i * 2 + 1] * (1.0 - f) + d[i * 2 + 3] * f) * c.vol;
            }
            let step = (self.pos * 4.0).floor() as i64;
            if step != self.last_step {
                self.last_step = step;
                let k = step.rem_euclid(16) as usize;
                for p in 0..self.steps.len() {
                    if self.steps[p][k] {
                        self.trigger(p);
                    }
                }
            }
            self.pos += bpm / 60.0 / self.out_rate;
        }

        self.tick_mix();
        self.tick_fx();

        // DJ deck'leri + crossfader (eşit güç)
        let or = self.out_rate;
        let (ga, gb) = ((self.xfade * FRAC_PI_2).cos(), (self.xfade * FRAC_PI_2).sin());
        let (al, ar) = self.decks[0].frame(or);
        let (bl, br) = self.decks[1].frame(or);
        l += al * ga + bl * gb;
        r += ar * ga + br * gb;

        // sample sesleri (pad / önizleme)
        let mut i = 0;
        while i < self.voices.len() {
            let v = &mut self.voices[i];
            let p = v.pos as usize;
            if p + 1 < v.data.len() / 2 {
                l += v.data[p * 2] * v.gain;
                r += v.data[p * 2 + 1] * v.gain;
                v.pos += v.rate as f64 / or;
                i += 1;
            } else {
                self.voices.swap_remove(i);
            }
        }

        // Echo efekti
        let len = self.echo.len();
        let d = ((self.fx_time as f64 * or) as usize).clamp(1, len - 1);
        let (el, er) = self.echo[(self.echo_w + len - d) % len];
        if self.fx_on {
            self.echo[self.echo_w] = (l + el * self.fx_fb, r + er * self.fx_fb);
            l += el * self.fx_mix;
            r += er * self.fx_mix;
        } else {
            self.echo[self.echo_w] = (l * 0.0, r * 0.0);
        }
        self.echo_w = (self.echo_w + 1) % len;

        let (l, r) = self.room.run(l, r, self.reverb, self.flanger, or as f32);
        let (l, r) = ((l * self.master).tanh(), (r * self.master).tanh());
        self.peak = (self.peak * 0.9995).max(l.abs()).max(r.abs());
        (l, r)
    }
}

pub fn start(engine: Arc<Mutex<Engine>>) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or("çıkış aygıtı bulunamadı")?;
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    if cfg.sample_format() != cpal::SampleFormat::F32 {
        return Err("çıkış aygıtı f32 formatını desteklemiyor".into());
    }
    let ch = cfg.channels() as usize;
    engine.lock().unwrap().out_rate = cfg.sample_rate().0 as f64;
    let sc: cpal::StreamConfig = cfg.into();
    let e = engine.clone();
    let stream = dev
        .build_output_stream(
            &sc,
            move |data: &mut [f32], _| {
                let mut g = e.lock().unwrap();
                for f in data.chunks_mut(ch) {
                    let (l, r) = g.frame_out();
                    f[0] = l;
                    if ch > 1 {
                        f[1] = r;
                    }
                    for x in f.iter_mut().skip(2) {
                        *x = 0.0;
                    }
                }
            },
            |err| eprintln!("ses hatası: {err}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automix_moves_to_queued_track_and_fx_loops() {
        let lib = build_lib();
        let demos = build_demos(&lib.drums);
        let mut e = Engine::new();
        e.set_loops(&lib.fx);
        e.loops[0].on = true;
        e.decks[0].load(demos[0].clone());
        e.decks[0].playing = true;
        e.decks[0].pos = demos[0].end as f64 - 20.0 * 44100.0;
        e.xfade = 0.0;
        e.queue.push_back(demos[1].clone());
        e.automix = true;
        for _ in 0..44100 * 22 {
            e.frame_out();
        }
        assert!(e.decks[1].playing && !e.decks[0].playing && e.trans.is_none());
        assert_eq!(e.xfade, 1.0);
        assert_eq!(e.decks[1].eq[0], 1.0);
    }

    #[test]
    fn demos_have_detectable_bpm_and_deck_makes_sound() {
        let lib = build_lib();
        assert_eq!(lib.drums.len(), 8);
        let demos = build_demos(&lib.drums);
        for (d, want) in demos.iter().zip([124.0f32, 140.0, 92.0]) {
            let (b, _) = detect_bpm(d);
            let ok = [b, b * 2.0, b / 2.0].iter().any(|x| (x - want).abs() < 2.5);
            println!("{} -> {b}", d.name);
            assert!(ok, "{}: bulunan {b}, beklenen {want}", d.name);
        }
        let mut e = Engine::new();
        e.decks[0].load(demos[0].clone());
        e.decks[0].playing = true;
        e.xfade = 0.0;
        let mut peak = 0.0f32;
        for _ in 0..44100 {
            let (l, _) = e.frame_out();
            peak = peak.max(l.abs());
        }
        assert!(peak > 0.05, "deck sessiz: {peak}");
        e.trigger(0);
        e.pads[0].s = Some(lib.drums[0].clone());
        e.trigger(0);
        let mut p2 = 0.0f32;
        for _ in 0..4410 {
            p2 = p2.max(e.frame_out().0.abs());
        }
        assert!(p2 > 0.05);
    }
}
