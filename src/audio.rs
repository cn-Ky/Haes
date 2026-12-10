use cpal::traits::*;
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
    meta::MetadataOptions, probe::Hint,
};

/// Tamamen bellekte, stereo interleaved f32 ses verisi.
pub struct Sample {
    pub name: String,
    pub data: Arc<Vec<f32>>,
    pub rate: u32,
    pub peaks: Vec<f32>,
}

impl Sample {
    pub fn frames(&self) -> usize {
        self.data.len() / 2
    }
    pub fn secs(&self) -> f64 {
        self.frames() as f64 / self.rate as f64
    }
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

    const N: usize = 1024;
    let frames = out.len() / 2;
    let per = (frames / N).max(1);
    let peaks = out
        .chunks(per * 2)
        .map(|c| c.iter().fold(0.0f32, |m, v| m.max(v.abs())))
        .collect();

    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(Sample { name, data: Arc::new(out), rate, peaks })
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
        Self { s, start_beat: 0.0, vol: 1.0, mute: false, solo: false, rate: 1.0, sync: false, src_bpm: 120.0 }
    }
    /// Çalma hızı çarpanı (sync açıksa proje BPM'ine göre).
    pub fn eff_rate(&self, bpm: f32) -> f32 {
        if self.sync { bpm / self.src_bpm.max(1.0) } else { self.rate }
    }
}

pub struct Pad {
    pub s: Option<Sample>,
    pub vol: f32,
}

struct Voice {
    pad: usize,
    pos: f64,
}

pub struct Engine {
    pub clips: Vec<Clip>,
    pub pads: Vec<Pad>,
    pub steps: Vec<[bool; 16]>,
    pub playing: bool,
    /// Zaman çizgisi konumu (beat cinsinden)
    pub pos: f64,
    pub bpm: f32,
    pub master: f32,
    pub loop_on: bool,
    pub loop_beats: f64,
    pub out_rate: f64,
    pub peak: f32,
    last_step: i64,
    voices: Vec<Voice>,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            clips: vec![],
            pads: (0..8).map(|_| Pad { s: None, vol: 1.0 }).collect(),
            steps: vec![[false; 16]; 8],
            playing: false,
            pos: 0.0,
            bpm: 120.0,
            master: 0.8,
            loop_on: false,
            loop_beats: 16.0,
            out_rate: 44100.0,
            peak: 0.0,
            last_step: -1,
            voices: vec![],
        }
    }

    pub fn trigger(&mut self, n: usize) {
        if self.pads[n].s.is_some() {
            self.voices.push(Voice { pad: n, pos: 0.0 });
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
                    if self.steps[p][k] && self.pads[p].s.is_some() {
                        self.voices.push(Voice { pad: p, pos: 0.0 });
                    }
                }
            }
            self.pos += bpm / 60.0 / self.out_rate;
        }

        let mut i = 0;
        while i < self.voices.len() {
            let pad = &self.pads[self.voices[i].pad];
            let done = match &pad.s {
                Some(s) => {
                    let p = self.voices[i].pos as usize;
                    if p + 1 < s.frames() {
                        l += s.data[p * 2] * pad.vol;
                        r += s.data[p * 2 + 1] * pad.vol;
                        self.voices[i].pos += s.rate as f64 / self.out_rate;
                        false
                    } else {
                        true
                    }
                }
                None => true,
            };
            if done {
                self.voices.swap_remove(i);
            } else {
                i += 1;
            }
        }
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
