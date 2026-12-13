// Windows'ta hiçbir zaman terminal penceresi açılmaz (debug dahil).
#![windows_subsystem = "windows"]

mod audio;
mod update;

use audio::*;
use eframe::egui::{self, vec2, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Sense, Slider, Stroke};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
};

const ICON: &[u8] = include_bytes!("../assets/icon_256.png");
const PPB: f32 = 36.0;
const LANE_H: f32 = 72.0;
const RULER_H: f32 = 24.0;
const BEATS: f32 = 128.0;
const KEYS: [Key; 8] = [Key::Q, Key::W, Key::E, Key::R, Key::A, Key::S, Key::D, Key::F];
const KEY_NAMES: [&str; 8] = ["Q", "W", "E", "R", "A", "S", "D", "F"];
const FX_KEYS: [Key; 7] = [Key::Z, Key::X, Key::C, Key::V, Key::B, Key::N, Key::M];
const ORANGE: Color32 = Color32::from_rgb(255, 158, 44);
const BG: Color32 = Color32::from_rgb(12, 14, 22);
const PANEL: Color32 = Color32::from_rgb(22, 26, 38);
const EDGE: Color32 = Color32::from_rgb(48, 56, 78);
const DECK_COL: [Color32; 2] = [Color32::from_rgb(255, 158, 44), Color32::from_rgb(44, 212, 255)];

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Dj,
    Studio,
}

#[derive(Clone, Copy)]
enum Target {
    Clip(bool),
    Pad(usize),
    Deck(usize),
    Demo,
    Queue,
}

type Loaded = (Target, Result<Sample, String>);

struct App {
    eng: Arc<Mutex<Engine>>,
    _stream: Option<cpal::Stream>,
    tx: mpsc::Sender<Loaded>,
    rx: mpsc::Receiver<Loaded>,
    msg: String,
    update: Arc<Mutex<update::Status>>,
    /// Güncelleme dosyayı değiştirmeden önceki program yolu
    exe: PathBuf,
    follow: bool,
    logo: egui::TextureHandle,
    tab: Tab,
    lib: Lib,
    demos: Vec<Sample>,
    user_files: Vec<PathBuf>,
}

fn lane_col(i: usize) -> Color32 {
    egui::ecolor::Hsva::new((i as f32 * 0.13) % 1.0, 0.65, 0.9, 1.0).into()
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s.to_string()
    }
}

fn fmt_time(secs: f64) -> String {
    format!("{:02}:{:02}", (secs / 60.0) as u32, (secs % 60.0) as u32)
}

fn end_beat(c: &Clip, bpm: f32) -> f64 {
    c.start_beat + c.s.secs() / c.eff_rate(bpm) as f64 * bpm as f64 / 60.0
}

fn scan(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    if depth > 4 || out.len() > 2000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            scan(&p, out, depth + 1);
        } else if is_audio(&p) || is_playlist(&p) {
            out.push(p);
        }
    }
}

fn load_icon() -> (Vec<u8>, u32, u32) {
    let img = image::load_from_memory(ICON).expect("ikon okunamadı").into_rgba8();
    let (w, h) = img.dimensions();
    (img.into_raw(), w, h)
}

fn theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(6, 8, 14);
    v.selection.bg_fill = ORANGE;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::BLACK);
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, EDGE);
    v.widgets.inactive.bg_fill = EDGE;
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(34, 40, 58);
    v.widgets.hovered.bg_fill = Color32::from_gray(62);
    v.widgets.hovered.weak_bg_fill = Color32::from_gray(62);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ORANGE);
    v.widgets.active.bg_fill = ORANGE.gamma_multiply(0.8);
    v.widgets.active.weak_bg_fill = ORANGE.gamma_multiply(0.8);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive, &mut v.widgets.open] {
        w.rounding = egui::Rounding::same(6.0);
    }
    ctx.set_visuals(v);
    let mut s = (*ctx.style()).clone();
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 5.0);
    s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(22.0));
    ctx.set_style(s);
}

/// Döner düğme: sürükle = ayarla, çift tık = sıfırla.
fn knob(ui: &mut egui::Ui, label: &str, v: &mut f32, min: f32, max: f32, reset: f32, col: Color32) {
    let (r, p) = ui.allocate_painter(vec2(58.0, 70.0), Sense::click_and_drag());
    if r.dragged() {
        *v = (*v + (r.drag_delta().x - r.drag_delta().y) * (max - min) / 150.0).clamp(min, max);
    }
    if r.double_clicked() {
        *v = reset;
    }
    let c = r.rect.center_top() + vec2(0.0, 27.0);
    let ang = |x: f32| (135.0 + 270.0 * (x - min) / (max - min)).to_radians();
    let at = |a: f32, rad: f32| c + vec2(a.cos(), a.sin()) * rad;
    let arc = |from: f32, to: f32, col: Color32| {
        let pts = (0..=32).map(|i| at(from + (to - from) * i as f32 / 32.0, 23.0)).collect();
        p.add(egui::Shape::line(pts, Stroke::new(3.5_f32, col)));
    };
    arc(ang(min), ang(max), EDGE);
    arc(ang(reset), ang(*v), col);
    p.circle(c, 17.0, Color32::from_rgb(34, 40, 58), Stroke::new(1.0_f32, if r.hovered() { col } else { EDGE }));
    p.line_segment([at(ang(*v), 6.0), at(ang(*v), 16.0)], Stroke::new(3.0_f32, Color32::WHITE));
    p.text(r.rect.center_bottom(), Align2::CENTER_BOTTOM, label, FontId::proportional(11.0), Color32::GRAY);
}

/// Dönen plak. Sürükleyerek parçayı ileri/geri itebilirsin.
fn platter(ui: &mut egui::Ui, d: &mut Deck, col: Color32) {
    let (r, p) = ui.allocate_painter(vec2(136.0, 136.0), Sense::drag());
    let c = r.rect.center();
    if let (true, Some(s)) = (r.dragged(), &d.s) {
        d.pos = (d.pos + r.drag_delta().x as f64 * 0.005 * s.rate as f64).clamp(0.0, s.frames() as f64);
    }
    p.circle(c, 66.0, Color32::from_rgb(5, 6, 10), Stroke::new(3.0_f32, if d.playing { col } else { EDGE }));
    for k in 0..6 {
        p.circle_stroke(c, 32.0 + k as f32 * 5.5, Stroke::new(1.0_f32, Color32::from_gray(28)));
    }
    p.circle_filled(c, 25.0, col.gamma_multiply(0.85));
    let a = (d.secs() * 33.333 / 60.0).fract() as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    let dir = vec2(a.cos(), a.sin());
    p.line_segment([c + dir * 8.0, c + dir * 62.0], Stroke::new(3.0_f32, Color32::WHITE));
    p.circle_filled(c, 4.0, BG);
}

/// Oynatma başlığının çevresindeki 8 saniye, beat çizgileriyle. Tiz içerik beyaza kayar.
fn zoom_wave(ui: &mut egui::Ui, d: &Deck, col: Color32) {
    let (r, p) = ui.allocate_painter(vec2(ui.available_width(), 84.0), Sense::hover());
    let rc = r.rect;
    p.rect_filled(rc, 6.0, Color32::from_rgb(6, 8, 14));
    let Some(s) = &d.s else { return };
    let span = 8.0 * s.rate as f64;
    let start = d.pos - span / 2.0;
    let per = span / rc.width() as f64 * 3.0;
    let mut i = 0;
    while (i as f32) * 3.0 < rc.width() {
        let a = start + i as f64 * per;
        let x = rc.left() + i as f32 * 3.0;
        i += 1;
        if a < 0.0 || (a + per) as usize >= s.frames() {
            continue;
        }
        let (mut peak, mut diff, mut sum) = (0.0f32, 0.0f32, 0.0f32);
        for f in (a as usize..(a + per) as usize).step_by(4) {
            let v = s.data[f * 2];
            peak = peak.max(v.abs());
            sum += v.abs();
            diff += (v - s.data[f * 2 + 2]).abs();
        }
        let hi = (diff / sum.max(0.001) * 2.0).min(1.0);
        let mix = |c: u8| (c as f32 + (255.0 - c as f32) * hi) as u8;
        let h = peak.min(1.0) * rc.height() * 0.46;
        p.line_segment([Pos2::new(x, rc.center().y - h), Pos2::new(x, rc.center().y + h)], Stroke::new(2.0_f32, Color32::from_rgb(mix(col.r()), mix(col.g()), mix(col.b()))));
    }
    let off = d.grid * s.rate as f64;
    let bl = d.beat_frames();
    let mut k = ((start - off) / bl).ceil() as i64;
    while off + k as f64 * bl < start + span {
        let x = rc.left() + ((off + k as f64 * bl - start) / span) as f32 * rc.width();
        let h = if k.rem_euclid(4) == 0 { rc.height() } else { 8.0 };
        p.line_segment([Pos2::new(x, rc.top()), Pos2::new(x, rc.top() + h)], Stroke::new(1.0_f32, Color32::from_white_alpha(70)));
        k += 1;
    }
    p.line_segment([rc.center_top(), rc.center_bottom()], Stroke::new(2.0_f32, Color32::from_rgb(255, 60, 90)));
}

fn deck_ui(ui: &mut egui::Ui, id: usize, d: &mut Deck, other_bpm: f32, demos: &[Sample], open: &mut Option<Target>, col: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("DECK {}", ["A", "B"][id])).heading().strong().color(col));
        let name = d.s.as_ref().map(|s| short(&s.name, 28)).unwrap_or("— parça yok —".into());
        ui.label(RichText::new(name).strong());
    });
    ui.horizontal(|ui| {
        if ui.button("📂 Aç").clicked() {
            *open = Some(Target::Deck(id));
        }
        egui::ComboBox::from_id_salt(("demo", id)).selected_text("Demo parça").show_ui(ui, |ui| {
            for s in demos {
                if ui.selectable_label(false, &s.name).clicked() {
                    d.load(s.clone());
                }
            }
        });
    });

    zoom_wave(ui, d, col);
    // Genel görünüm (tıkla = ileri/geri sar)
    let (r, p) = ui.allocate_painter(vec2(ui.available_width(), 34.0), Sense::click_and_drag());
    p.rect_filled(r.rect, 4.0, Color32::from_rgb(13, 13, 17));
    if let Some(s) = &d.s {
        let (w, n, tot) = (r.rect.width(), s.peaks.len(), s.frames() as f64);
        let mid = r.rect.center().y;
        let mut x = 0.0;
        while x < w && n > 0 {
            let a = s.peaks[(((x / w) * n as f32) as usize).min(n - 1)] * r.rect.height() * 0.46;
            p.line_segment([Pos2::new(r.rect.left() + x, mid - a), Pos2::new(r.rect.left() + x, mid + a)], Stroke::new(1.0_f32, col.gamma_multiply(0.7)));
            x += 2.0;
        }
        let xf = |pos: f64| r.rect.left() + (pos / tot) as f32 * w;
        if d.loop_on {
            p.rect_filled(Rect::from_min_max(Pos2::new(xf(d.loop_in), r.rect.top()), Pos2::new(xf(d.loop_out), r.rect.bottom())), 0.0, Color32::from_rgba_unmultiplied(80, 220, 120, 60));
        }
        for (k, c) in d.cues.iter().enumerate() {
            if let Some(c) = c {
                p.line_segment([Pos2::new(xf(*c), r.rect.top()), Pos2::new(xf(*c), r.rect.bottom())], Stroke::new(1.5_f32, Color32::from_rgb(255, 80, 120)));
                p.text(Pos2::new(xf(*c) + 3.0, r.rect.top() + 2.0), Align2::LEFT_TOP, format!("{}", k + 1), FontId::monospace(11.0), Color32::WHITE);
            }
        }
        p.line_segment([Pos2::new(xf(d.pos), r.rect.top()), Pos2::new(xf(d.pos), r.rect.bottom())], Stroke::new(2.0_f32, Color32::WHITE));
        if r.clicked() || r.dragged() {
            if let Some(pp) = r.interact_pointer_pos() {
                d.pos = (((pp.x - r.rect.left()) / w).clamp(0.0, 1.0) as f64) * tot;
            }
        }
    }

    ui.horizontal(|ui| {
        let total = d.s.as_ref().map(|s| s.secs()).unwrap_or(0.0);
        ui.monospace(format!("{} / {}", fmt_time(d.secs()), fmt_time(total)));
        ui.label(RichText::new(format!("{:.1} BPM", d.eff_bpm())).strong().color(col));
        ui.label("(orijinal");
        ui.add(egui::DragValue::new(&mut d.bpm).range(40.0..=220.0).speed(0.1));
        ui.label(")");
    });

    ui.horizontal(|ui| {
    platter(ui, d, col);
    ui.vertical(|ui| {
    ui.horizontal(|ui| {
        let pb = egui::Button::new(RichText::new(if d.playing { "⏸ DURDUR" } else { "▶ ÇAL" }).strong().color(if d.playing { Color32::BLACK } else { Color32::WHITE }))
            .fill(if d.playing { col } else { Color32::from_gray(50) })
            .min_size(vec2(100.0, 34.0));
        if ui.add(pb).clicked() {
            d.playing = !d.playing;
        }
        if ui.add(egui::Button::new("CUE").min_size(vec2(60.0, 34.0))).clicked() {
            if d.playing {
                d.playing = false;
                d.pos = d.cue_main;
            } else {
                d.cue_main = d.pos;
            }
        }
        if ui.add(egui::Button::new("SYNC").min_size(vec2(60.0, 34.0))).clicked() && other_bpm > 0.0 && d.bpm > 0.0 {
            d.tempo = (other_bpm / d.bpm).clamp(0.84, 1.16);
        }
    });

    ui.horizontal(|ui| {
        ui.label("Tempo");
        let r = ui.add(Slider::new(&mut d.tempo, 0.84..=1.16).custom_formatter(|v, _| format!("{:+.1}%", (v - 1.0) * 100.0)));
        if r.double_clicked() {
            d.tempo = 1.0;
        }
    });

    ui.horizontal(|ui| {
        ui.label("Hot cue");
        for k in 0..4 {
            let set = d.cues[k].is_some();
            let b = egui::Button::new(format!("{}", k + 1)).fill(if set { col.gamma_multiply(0.55) } else { Color32::from_gray(40) }).min_size(vec2(34.0, 28.0));
            let r = ui.add(b);
            if r.clicked() {
                match d.cues[k] {
                    Some(c) => {
                        d.pos = c;
                        d.playing = true;
                    }
                    None => d.cues[k] = Some(d.pos),
                }
            }
            if r.secondary_clicked() {
                d.cues[k] = None;
            }
        }
        ui.label(RichText::new("(sağ tık = sil)").small().weak());
    });

    ui.horizontal(|ui| {
        ui.label("Döngü");
        for n in [1.0, 2.0, 4.0, 8.0, 16.0] {
            if ui.add(egui::Button::new(format!("{n}")).min_size(vec2(30.0, 28.0))).clicked() {
                d.set_loop(n);
            }
        }
        if ui.add(egui::Button::new("ÇIK").fill(if d.loop_on { Color32::from_rgb(40, 150, 80) } else { Color32::from_gray(40) })).clicked() {
            d.loop_on = false;
        }
    });

    });
    });

    ui.horizontal(|ui| {
        knob(ui, "VOL", &mut d.vol, 0.0, 1.2, 1.0, col);
        knob(ui, "HIGH", &mut d.eq[2], 0.0, 1.5, 1.0, col);
        knob(ui, "MID", &mut d.eq[1], 0.0, 1.5, 1.0, col);
        knob(ui, "LOW", &mut d.eq[0], 0.0, 1.5, 1.0, col);
        knob(ui, "LP · HP", &mut d.filter, -1.0, 1.0, 0.0, col);
    });
}

impl App {
    fn load(&self, t: Target, paths: Vec<PathBuf>) {
        let mut files = Vec::new();
        let mut seq = false;
        for p in paths {
            if is_playlist(&p) {
                seq = true;
                files.extend(parse_m3u(&p));
            } else {
                files.push(p);
            }
        }
        let t = if let Target::Clip(_) = t { Target::Clip(seq) } else { t };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for f in files {
                let _ = tx.send((t, decode(&f)));
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        ctx.request_repaint();
        let mut open: Option<Target> = None;
        let mut open_folder = false;
        let mut to_load: Vec<(Target, PathBuf)> = vec![];

        // Sürükle-bırak
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            let t = if self.tab == Tab::Dj {
                Target::Deck(if self.eng.lock().unwrap().decks[0].s.is_none() { 0 } else { 1 })
            } else {
                Target::Clip(false)
            };
            self.load(t, dropped);
        }

        // Arka planda hazırlanan sesleri yerleştir
        while let Ok((t, r)) = self.rx.try_recv() {
            match r {
                Err(m) => self.msg = m,
                Ok(s) => match t {
                    Target::Demo => self.demos.push(s),
                    Target::Queue => self.eng.lock().unwrap().queue.push_back(s),
                    Target::Deck(i) => self.eng.lock().unwrap().decks[i].load(s),
                    Target::Pad(i) => self.eng.lock().unwrap().pads[i].s = Some(s),
                    Target::Clip(seq) => {
                        let mut g = self.eng.lock().unwrap();
                        let bpm = g.bpm;
                        let end = if seq { g.clips.iter().map(|c| end_beat(c, bpm)).fold(0.0, f64::max) } else { 0.0 };
                        let mut c = Clip::new(s);
                        c.start_beat = (end / 4.0).ceil() * 4.0;
                        g.clips.push(c);
                        self.msg.clear();
                    }
                },
            }
        }

        let eng = self.eng.clone();
        let mut guard = eng.lock().unwrap();
        let e: &mut Engine = &mut guard;
        let tab = self.tab;

        ctx.input(|i| {
            if tab == Tab::Studio && i.key_pressed(Key::Space) {
                e.playing = !e.playing;
            }
            if tab == Tab::Dj {
                if i.key_pressed(Key::Num1) {
                    e.decks[0].playing = !e.decks[0].playing;
                }
                if i.key_pressed(Key::Num2) {
                    e.decks[1].playing = !e.decks[1].playing;
                }
                if i.key_pressed(Key::ArrowLeft) {
                    e.xfade = (e.xfade - 0.1).max(0.0);
                }
                if i.key_pressed(Key::ArrowRight) {
                    e.xfade = (e.xfade + 0.1).min(1.0);
                }
            }
            for (n, k) in FX_KEYS.iter().enumerate() {
                if i.key_pressed(*k) {
                    if let Some(l) = e.loops.get_mut(n) {
                        l.on = !l.on;
                    }
                }
            }
            for (n, k) in KEYS.iter().enumerate() {
                if i.key_pressed(*k) {
                    e.trigger(n);
                }
            }
        });

        // ---- Üst çubuk ----
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.image((self.logo.id(), vec2(30.0, 30.0)));
                ui.heading(RichText::new("HAES").strong().color(ORANGE));
                ui.selectable_value(&mut self.tab, Tab::Dj, "🎧 DJ");
                ui.selectable_value(&mut self.tab, Tab::Studio, "🎹 Stüdyo");
                ui.separator();
                if tab == Tab::Studio {
                    let pb = egui::Button::new(RichText::new(if e.playing { "⏸ Duraklat" } else { "▶ Oynat" }).strong().color(if e.playing { Color32::BLACK } else { Color32::WHITE }))
                        .fill(if e.playing { ORANGE } else { Color32::from_gray(50) });
                    if ui.add(pb).clicked() {
                        e.playing = !e.playing;
                    }
                    if ui.button("⏹ Durdur").clicked() {
                        e.stop();
                    }
                    ui.label("BPM");
                    ui.add(egui::DragValue::new(&mut e.bpm).range(40.0..=240.0).speed(0.2));
                    ui.checkbox(&mut self.follow, "Takip");
                    ui.checkbox(&mut e.loop_on, "Döngü");
                    ui.add(egui::DragValue::new(&mut e.loop_beats).range(4.0..=128.0).suffix(" beat"));
                    if ui.button("➕ Şarkı / playlist").clicked() {
                        open = Some(Target::Clip(false));
                    }
                    let b = e.pos.floor() as i64;
                    ui.monospace(format!("{}.{}", b / 4 + 1, b % 4 + 1));
                    ui.separator();
                }
                ui.label("Master");
                ui.add(Slider::new(&mut e.master, 0.0..=1.5).show_value(false));
                ui.add(egui::ProgressBar::new(e.peak.min(1.0)).desired_width(70.0));
                let status = self.update.lock().unwrap().clone();
                match status {
                    update::Status::Idle => {}
                    update::Status::Downloading(v) => {
                        ui.spinner();
                        ui.label(format!("{v} indiriliyor…"));
                    }
                    update::Status::Ready(v) => {
                        // Canlı performans kesilmesin: yeniden başlatma kullanıcıya bırakılır
                        if ui.button(format!("{v} kuruldu, yeniden başlat")).clicked() && std::process::Command::new(&self.exe).spawn().is_ok() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    update::Status::Failed(m) => {
                        ui.colored_label(Color32::LIGHT_RED, "Güncelleme başarısız").on_hover_text(m);
                    }
                }
                if !self.msg.is_empty() {
                    ui.colored_label(Color32::LIGHT_RED, &self.msg);
                }
            });
        });

        // ---- DJ: otomatik mix + döngü efektleri ----
        if tab == Tab::Dj {
            egui::TopBottomPanel::bottom("mix").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.toggle_value(&mut e.automix, "🔀 OTO MİX").on_hover_text("Parça biterken sıradakine tempo eşli geçer").changed() && !e.automix {
                        e.cancel_mix();
                    }
                    ui.label("Geçiş:");
                    for n in [8.0, 16.0, 32.0] {
                        ui.selectable_value(&mut e.mix_beats, n, format!("{n} vuruş"));
                    }
                    if ui.button("⏭ Şimdi geç").clicked() && e.trans.is_none() {
                        e.mix_now = true;
                    }
                    if let Some(t) = &e.trans {
                        ui.add(egui::ProgressBar::new(t.p as f32).desired_width(160.0).text("geçiş"));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Sıra ({}):", e.queue.len()));
                    let mut del = None;
                    for (i, s) in e.queue.iter().enumerate() {
                        if ui.small_button(format!("{}. {} ✖", i + 1, short(&s.name, 18))).clicked() {
                            del = Some(i);
                        }
                    }
                    if let Some(i) = del {
                        e.queue.remove(i);
                    }
                    if e.queue.is_empty() {
                        ui.label(RichText::new("kütüphaneden “Sıra” ile parça ekle").weak());
                    }
                });
                ui.separator();
                ui.label(RichText::new("Döngü efektleri (vuruşa kilitli)").strong());
                egui::Grid::new("fx").num_columns(4).show(ui, |ui| {
                    for (k, l) in e.loops.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let key = ["Z", "X", "C", "V", "B", "N", "M"].get(k).copied().unwrap_or("");
                            ui.add_sized([100.0, 22.0], egui::SelectableLabel::new(l.on, format!("{key} {}", l.s.name))).clicked().then(|| l.on = !l.on);
                            ui.add(egui::DragValue::new(&mut l.beats).range(0.5..=32.0).speed(0.1).suffix(" v"));
                            ui.spacing_mut().slider_width = 50.0;
                            ui.add(Slider::new(&mut l.vol, 0.0..=1.2).show_value(false));
                        });
                        if k % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
            });
        }

        // ---- Stüdyo: pad + sequencer ----
        if tab == Tab::Studio {
            egui::TopBottomPanel::bottom("pads").min_height(280.0).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Pad sampler + 16 adım sequencer").strong());
                    ui.label("Hazır ritim:");
                    egui::ComboBox::from_id_salt("preset").selected_text("seç…").height(400.0).show_ui(ui, |ui| {
                        for (i, (n, bpm, _)) in PRESETS.iter().enumerate() {
                            if ui.selectable_label(false, format!("{n}  ({bpm} BPM)")).clicked() {
                                e.preset(i);
                            }
                        }
                    });
                    if ui.button("Temizle").clicked() {
                        e.preset(99);
                    }
                });
                let cur = e.cur_step();
                for p in 0..8 {
                    ui.horizontal(|ui| {
                        let name = e.pads[p].s.as_ref().map(|s| short(&s.name, 10)).unwrap_or("boş".into());
                        if ui.add_sized([110.0, 26.0], egui::Button::new(format!("{}  {}", KEY_NAMES[p], name))).clicked() {
                            e.trigger(p);
                        }
                        egui::ComboBox::from_id_salt(("padsel", p)).width(70.0).selected_text("ses").show_ui(ui, |ui| {
                            for s in self.lib.drums.iter().chain(&self.lib.fx) {
                                if ui.selectable_label(false, &s.name).clicked() {
                                    e.pads[p].s = Some(s.clone());
                                }
                            }
                        });
                        if ui.small_button("📂").clicked() {
                            open = Some(Target::Pad(p));
                        }
                        ui.add(Slider::new(&mut e.pads[p].vol, 0.0..=1.5).show_value(false));
                        for s in 0..16 {
                            let on = e.steps[p][s];
                            let fill = if on { ORANGE } else if s % 4 == 0 { Color32::from_gray(60) } else { Color32::from_gray(38) };
                            let mut b = egui::Button::new("").fill(fill).min_size(vec2(24.0, 24.0));
                            if s as i64 == cur {
                                b = b.stroke(Stroke::new(2.0_f32, Color32::WHITE));
                            }
                            if ui.add(b).clicked() {
                                e.steps[p][s] = !on;
                            }
                        }
                    });
                }
            });

            egui::SidePanel::left("mixer").exact_width(290.0).show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(RULER_H);
                let mut del = None;
                for (i, c) in e.clips.iter_mut().enumerate() {
                    ui.allocate_ui(vec2(ui.available_width(), LANE_H), |ui| {
                        ui.horizontal(|ui| {
                            ui.colored_label(lane_col(i), "■");
                            ui.label(short(&c.s.name, 26));
                            if ui.small_button("✖").clicked() {
                                del = Some(i);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.add(Slider::new(&mut c.vol, 0.0..=1.5).show_value(false));
                            ui.toggle_value(&mut c.mute, "M");
                            ui.toggle_value(&mut c.solo, "S");
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut c.sync, "Sync");
                            if c.sync {
                                ui.add(egui::DragValue::new(&mut c.src_bpm).range(40.0..=240.0).prefix("şarkı BPM "));
                            } else {
                                ui.add(egui::DragValue::new(&mut c.rate).range(0.5..=2.0).speed(0.005).prefix("hız "));
                            }
                        });
                    });
                }
                if let Some(i) = del {
                    e.clips.remove(i);
                }
            });
        }

        // ---- Kütüphane (sağ) ----
        egui::SidePanel::right("lib").exact_width(300.0).show(ctx, |ui| {
            ui.heading("Kütüphane");
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::CollapsingHeader::new("🎵 Demo parçalar").default_open(true).show(ui, |ui| {
                    if self.demos.is_empty() {
                        ui.label(RichText::new("hazırlanıyor…").weak());
                    }
                    for s in &self.demos {
                        ui.horizontal(|ui| {
                            ui.label(short(&s.name, 13));
                            if ui.small_button("A").clicked() {
                                e.decks[0].load(s.clone());
                            }
                            if ui.small_button("B").clicked() {
                                e.decks[1].load(s.clone());
                            }
                            if ui.small_button("Sıra").on_hover_text("Mix sırasına ekle").clicked() {
                                e.queue.push_back(s.clone());
                            }
                            if ui.small_button("+").on_hover_text("Stüdyo zaman çizgisine ekle").clicked() {
                                let mut c = Clip::new(s.clone());
                                c.sync = true;
                                e.clips.push(c);
                            }
                        });
                    }
                });
                egui::CollapsingHeader::new("🥁 Davul / ses efektleri").default_open(true).show(ui, |ui| {
                    for s in self.lib.drums.iter().chain(&self.lib.fx) {
                        ui.horizontal(|ui| {
                            ui.label(&s.name);
                            if ui.small_button("▶").on_hover_text("Dinle").clicked() {
                                e.audition(s);
                            }
                        });
                    }
                });
                egui::CollapsingHeader::new("📁 Kendi dosyaların").default_open(true).show(ui, |ui| {
                    if ui.button("Klasör seç…").clicked() {
                        open_folder = true;
                    }
                    for p in &self.user_files {
                        let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        ui.horizontal(|ui| {
                            ui.label(short(&name, 15));
                            if ui.small_button("A").clicked() {
                                to_load.push((Target::Deck(0), p.clone()));
                            }
                            if ui.small_button("B").clicked() {
                                to_load.push((Target::Deck(1), p.clone()));
                            }
                            if ui.small_button("Sıra").on_hover_text("Mix sırasına ekle").clicked() {
                                to_load.push((Target::Queue, p.clone()));
                            }
                            if ui.small_button("+").clicked() {
                                to_load.push((Target::Clip(false), p.clone()));
                            }
                        });
                    }
                });
            });
        });

        // ---- Orta alan ----
        if tab == Tab::Dj {
            egui::CentralPanel::default().show(ctx, |ui| {
              egui::ScrollArea::vertical().show(ui, |ui| {
                let bpms = [e.decks[0].eff_bpm(), e.decks[1].eff_bpm()];
                ui.columns(2, |cols| {
                    for (i, ui) in cols.iter_mut().enumerate() {
                        let edge = if e.decks[i].playing { DECK_COL[i] } else { EDGE };
                        egui::Frame::none().fill(PANEL).stroke(Stroke::new(1.5_f32, edge)).rounding(12.0).inner_margin(12.0).show(ui, |ui| {
                            deck_ui(ui, i, &mut e.decks[i], bpms[1 - i], &self.demos, &mut open, DECK_COL[i]);
                        });
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("A").strong().color(DECK_COL[0]));
                    ui.spacing_mut().slider_width = 360.0;
                    let r = ui.add(Slider::new(&mut e.xfade, 0.0..=1.0).show_value(false));
                    if r.double_clicked() {
                        e.xfade = 0.5;
                    }
                    ui.label(RichText::new("B").strong().color(DECK_COL[1]));
                    ui.spacing_mut().slider_width = 110.0;
                    ui.separator();
                    ui.checkbox(&mut e.fx_on, "ECHO");
                    ui.add(Slider::new(&mut e.fx_mix, 0.0..=1.0).text("mix"));
                    ui.add(Slider::new(&mut e.fx_fb, 0.0..=0.9).text("tekrar"));
                    ui.add(Slider::new(&mut e.fx_time, 0.05..=1.0).text("süre"));
                });
                ui.horizontal(|ui| {
                    knob(ui, "REVERB", &mut e.reverb, 0.0, 1.0, 0.0, ORANGE);
                    knob(ui, "FLANGER", &mut e.flanger, 0.0, 0.9, 0.0, DECK_COL[1]);
                });
                ui.label(RichText::new("Kısayollar: 1 / 2 = Deck A / B çal-durdur · Sol/sağ ok = crossfader · Q W E R A S D F = padler · Z X C V B N M = döngü efektleri").small().weak());
              });
            });
        } else {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    let lanes = e.clips.len().max(1) as f32;
                    let bpm0 = e.bpm;
                    let total = e.clips.iter().map(|c| end_beat(c, bpm0)).fold(BEATS as f64, f64::max) as f32 + 16.0;
                    let (resp, p) = ui.allocate_painter(vec2(total * PPB, RULER_H + lanes * LANE_H), Sense::click());
                    let o = resp.rect.min;
                    let h = resp.rect.height();
                    for b in 0..total as i32 {
                        let x = o.x + b as f32 * PPB;
                        let bar = b % 4 == 0;
                        let g = Color32::from_gray(if bar { 70 } else { 38 });
                        p.line_segment([Pos2::new(x, o.y + if bar { 4.0 } else { 14.0 }), Pos2::new(x, o.y + h)], Stroke::new(1.0_f32, g));
                        if bar {
                            p.text(Pos2::new(x + 3.0, o.y + 2.0), Align2::LEFT_TOP, format!("{}", b / 4 + 1), FontId::monospace(11.0), Color32::GRAY);
                        }
                    }
                    if resp.clicked() {
                        if let Some(pp) = resp.interact_pointer_pos() {
                            if pp.y < o.y + RULER_H {
                                e.seek(((pp.x - o.x) / PPB).max(0.0) as f64);
                            }
                        }
                    }
                    let bpm = e.bpm;
                    for (i, c) in e.clips.iter_mut().enumerate() {
                        let w = (c.s.secs() / c.eff_rate(bpm) as f64 * bpm as f64 / 60.0) as f32 * PPB;
                        let r = Rect::from_min_size(Pos2::new(o.x + c.start_beat as f32 * PPB, o.y + RULER_H + i as f32 * LANE_H + 2.0), vec2(w, LANE_H - 4.0));
                        let rs = ui.interact(r, ui.id().with(("clip", i)), Sense::drag());
                        if rs.dragged() {
                            c.start_beat = (c.start_beat + rs.drag_delta().x as f64 / PPB as f64).max(0.0);
                        }
                        if rs.drag_stopped() {
                            c.start_beat = (c.start_beat * 4.0).round() / 4.0;
                        }
                        let col = lane_col(i);
                        p.rect_filled(r, 4.0, col.gamma_multiply(0.25));
                        p.rect_stroke(r, 4.0, Stroke::new(1.0_f32, col));
                        let (mid, hh, n) = (r.center().y, r.height() * 0.45, c.s.peaks.len());
                        let mut x = r.left();
                        while x < r.right() && n > 0 {
                            let k = (((x - r.left()) / w) * n as f32) as usize;
                            let a = c.s.peaks[k.min(n - 1)] * hh;
                            p.line_segment([Pos2::new(x, mid - a), Pos2::new(x, mid + a)], Stroke::new(1.0_f32, col));
                            x += 2.0;
                        }
                    }
                    let x = o.x + e.pos as f32 * PPB;
                    p.line_segment([Pos2::new(x, o.y), Pos2::new(x, o.y + h)], Stroke::new(2.0_f32, ORANGE));
                    if self.follow && e.playing {
                        ui.scroll_to_rect(Rect::from_center_size(Pos2::new(x, o.y + h / 2.0), vec2(2.0, 2.0)), Some(egui::Align::Center));
                    }
                });
            });
        }

        drop(guard); // Dosya diyalogları ses motorunu kilitlemesin

        let filter = ["mp3", "wav", "flac", "ogg", "m4a", "aac", "m3u", "m3u8"];
        if let Some(t) = open {
            let dlg = rfd::FileDialog::new().add_filter("Ses", &filter);
            let files = match t {
                Target::Clip(_) => dlg.pick_files(),
                _ => dlg.pick_file().map(|f| vec![f]),
            };
            if let Some(f) = files {
                self.load(t, f);
            }
        }
        if open_folder {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                let mut v = vec![];
                scan(&d, &mut v, 0);
                v.sort();
                self.user_files = v;
            }
        }
        for (t, p) in to_load {
            self.load(t, vec![p]);
        }
    }
}

fn main() -> eframe::Result<()> {
    let eng = Arc::new(Mutex::new(Engine::new()));
    let lib = build_lib();
    {
        let mut g = eng.lock().unwrap();
        for (i, s) in lib.drums.iter().enumerate() {
            g.pads[i].s = Some(s.clone());
        }
        g.preset(0);
        g.set_loops(&lib.fx);
    }
    let (tx, rx) = mpsc::channel::<Loaded>();
    {
        let (tx, dr) = (tx.clone(), lib.drums.clone());
        std::thread::spawn(move || {
            for s in build_demos(&dr) {
                let _ = tx.send((Target::Demo, Ok(s)));
            }
        });
    }
    let (stream, msg) = match start(eng.clone()) {
        Ok(s) => (Some(s), String::new()),
        Err(e) => (None, format!("Ses: {e}")),
    };
    let exe = std::env::current_exe().unwrap_or_default();
    let status = Arc::new(Mutex::new(update::Status::default()));
    update::spawn(status.clone());
    let icon = load_icon();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 940.0])
            .with_min_inner_size([1100.0, 650.0])
            .with_title("Haes")
            .with_app_id("haes")
            .with_icon(egui::IconData { rgba: icon.0.clone(), width: icon.1, height: icon.2 }),
        ..Default::default()
    };
    eframe::run_native(
        "Haes",
        opts,
        Box::new(move |cc| {
            theme(&cc.egui_ctx);
            let img = egui::ColorImage::from_rgba_unmultiplied([icon.1 as usize, icon.2 as usize], &icon.0);
            let logo = cc.egui_ctx.load_texture("logo", img, Default::default());
            Ok(Box::new(App { update: status, exe, eng, _stream: stream, tx, rx, msg, follow: true, logo, tab: Tab::Dj, lib, demos: vec![], user_files: vec![] }))
        }),
    )
}
