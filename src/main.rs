// Windows'ta hiçbir zaman terminal penceresi açılmaz (debug dahil).
#![windows_subsystem = "windows"]

mod audio;

use audio::*;
use eframe::egui::{self, vec2, Align2, Color32, FontId, Key, Pos2, Rect, Sense, Slider, Stroke};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
};

const ICON: &[u8] = include_bytes!("../assets/icon_256.png");
const PPB: f32 = 36.0; // beat başına piksel
const LANE_H: f32 = 72.0;
const RULER_H: f32 = 24.0;
const BEATS: f32 = 128.0;
const KEYS: [Key; 8] = [Key::Q, Key::W, Key::E, Key::R, Key::A, Key::S, Key::D, Key::F];
const KEY_NAMES: [&str; 8] = ["Q", "W", "E", "R", "A", "S", "D", "F"];
const ORANGE: Color32 = Color32::from_rgb(255, 140, 0);

type Loaded = (Option<usize>, bool, Result<Sample, String>);

struct App {
    eng: Arc<Mutex<Engine>>,
    _stream: Option<cpal::Stream>,
    tx: mpsc::Sender<Loaded>,
    rx: mpsc::Receiver<Loaded>,
    msg: String,
    follow: bool,
    logo: egui::TextureHandle,
}

fn load_icon() -> (Vec<u8>, u32, u32) {
    let img = image::load_from_memory(ICON).expect("ikon okunamadı").into_rgba8();
    let (w, h) = img.dimensions();
    (img.into_raw(), w, h)
}

fn theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(20, 20, 26);
    v.window_fill = Color32::from_rgb(26, 26, 33);
    v.extreme_bg_color = Color32::from_rgb(13, 13, 17);
    v.selection.bg_fill = ORANGE;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::BLACK);
    v.hyperlink_color = ORANGE;
    v.widgets.noninteractive.bg_fill = Color32::from_rgb(20, 20, 26);
    v.widgets.inactive.bg_fill = Color32::from_gray(42);
    v.widgets.inactive.weak_bg_fill = Color32::from_gray(42);
    v.widgets.hovered.bg_fill = Color32::from_gray(62);
    v.widgets.hovered.weak_bg_fill = Color32::from_gray(62);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ORANGE);
    v.widgets.active.bg_fill = ORANGE.gamma_multiply(0.8);
    v.widgets.active.weak_bg_fill = ORANGE.gamma_multiply(0.8);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.noninteractive,
        &mut v.widgets.open,
    ] {
        w.rounding = egui::Rounding::same(6.0);
    }
    ctx.set_visuals(v);
    let mut s = (*ctx.style()).clone();
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 5.0);
    s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(22.0));
    ctx.set_style(s);
}

fn end_beat(c: &Clip, bpm: f32) -> f64 {
    c.start_beat + c.s.secs() / c.eff_rate(bpm) as f64 * bpm as f64 / 60.0
}

fn lane_col(i: usize) -> Color32 {
    egui::ecolor::Hsva::new((i as f32 * 0.13) % 1.0, 0.65, 0.9, 1.0).into()
}

impl App {
    fn load(&self, paths: Vec<PathBuf>, pad: Option<usize>) {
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
        let tx = self.tx.clone();
        // Tek iş parçacığı: playlist sırası korunur
        std::thread::spawn(move || {
            for f in files {
                let _ = tx.send((pad, seq, decode(&f)));
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        ctx.request_repaint();
        let mut add = false;
        let mut pad_load: Option<usize> = None;

        // Sürükle-bırak ile şarkı ekleme
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            self.load(dropped, None);
        }

        // Arka planda çözülen dosyaları motora ekle
        while let Ok((pad, seq, r)) = self.rx.try_recv() {
            match r {
                Ok(s) => {
                    let mut e = self.eng.lock().unwrap();
                    match pad {
                        Some(i) => e.pads[i].s = Some(s),
                        None => {
                            // Playlist ise bir önceki şarkının bittiği ölçüden başlat
                            let bpm = e.bpm;
                            let end = if seq {
                                e.clips.iter().map(|c| end_beat(c, bpm)).fold(0.0, f64::max)
                            } else {
                                0.0
                            };
                            let mut c = Clip::new(s);
                            c.start_beat = (end / 4.0).ceil() * 4.0;
                            e.clips.push(c);
                        }
                    }
                    self.msg.clear();
                }
                Err(m) => self.msg = m,
            }
        }

        let eng = self.eng.clone();
        let mut e = eng.lock().unwrap();

        ctx.input(|i| {
            if i.key_pressed(Key::Space) {
                e.playing = !e.playing;
            }
            for (n, k) in KEYS.iter().enumerate() {
                if i.key_pressed(*k) {
                    e.trigger(n);
                }
            }
        });

        // ---- Transport ----
        egui::TopBottomPanel::top("transport").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.image((self.logo.id(), vec2(30.0, 30.0)));
                ui.heading(egui::RichText::new("HAES").strong().color(ORANGE));
                let pb = egui::Button::new(
                    egui::RichText::new(if e.playing { "⏸ Duraklat" } else { "▶ Oynat" })
                        .strong()
                        .color(if e.playing { Color32::BLACK } else { Color32::WHITE }),
                )
                .fill(if e.playing { ORANGE } else { Color32::from_gray(50) });
                if ui.add(pb).clicked() {
                    e.playing = !e.playing;
                }
                if ui.button("⏹ Durdur").clicked() {
                    e.stop();
                }
                ui.label("BPM");
                ui.add(egui::DragValue::new(&mut e.bpm).range(40.0..=240.0).speed(0.2));
                ui.label("Master");
                ui.add(Slider::new(&mut e.master, 0.0..=1.5).show_value(false));
                ui.add(egui::ProgressBar::new(e.peak.min(1.0)).desired_width(70.0));
                ui.checkbox(&mut self.follow, "Takip");
                ui.checkbox(&mut e.loop_on, "Döngü");
                ui.add(egui::DragValue::new(&mut e.loop_beats).range(4.0..=128.0).suffix(" beat"));
                if ui.button("➕ Şarkı / playlist").clicked() {
                    add = true;
                }
                let b = e.pos.floor() as i64;
                ui.monospace(format!("{}.{}", b / 4 + 1, b % 4 + 1));
                if !self.msg.is_empty() {
                    ui.colored_label(Color32::LIGHT_RED, &self.msg);
                }
            });
        });

        // ---- Pad sampler + 16 adım sequencer ----
        egui::TopBottomPanel::bottom("pads").min_height(260.0).show(ctx, |ui| {
            ui.label("Pad sampler + 16 adım sequencer  (Q W E R / A S D F ile tetikle)");
            let cur = e.cur_step();
            for p in 0..8 {
                ui.horizontal(|ui| {
                    let name = e.pads[p].s.as_ref().map(|s| s.name.clone()).unwrap_or("— boş —".into());
                    let btn = egui::Button::new(format!("{}  {}", KEY_NAMES[p], name));
                    if ui.add_sized([150.0, 26.0], btn).clicked() {
                        e.trigger(p);
                    }
                    if ui.small_button("📂").clicked() {
                        pad_load = Some(p);
                    }
                    ui.add(Slider::new(&mut e.pads[p].vol, 0.0..=1.5).show_value(false));
                    for s in 0..16 {
                        let on = e.steps[p][s];
                        let fill = if on {
                            ORANGE
                        } else if s % 4 == 0 {
                            Color32::from_gray(60)
                        } else {
                            Color32::from_gray(38)
                        };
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

        // ---- Mikser (sol) ----
        egui::SidePanel::left("mixer").exact_width(300.0).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(RULER_H);
            let mut del = None;
            for (i, c) in e.clips.iter_mut().enumerate() {
                ui.allocate_ui(vec2(ui.available_width(), LANE_H), |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(lane_col(i), "■");
                        ui.label(&c.s.name);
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

        // ---- Playlist / zaman çizgisi ----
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
                    p.line_segment(
                        [Pos2::new(x, o.y + if bar { 4.0 } else { 14.0 }), Pos2::new(x, o.y + h)],
                        Stroke::new(1.0_f32, g),
                    );
                    if bar {
                        p.text(
                            Pos2::new(x + 3.0, o.y + 2.0),
                            Align2::LEFT_TOP,
                            format!("{}", b / 4 + 1),
                            FontId::monospace(11.0),
                            Color32::GRAY,
                        );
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
                    let r = Rect::from_min_size(
                        Pos2::new(o.x + c.start_beat as f32 * PPB, o.y + RULER_H + i as f32 * LANE_H + 2.0),
                        vec2(w, LANE_H - 4.0),
                    );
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
                    let r = Rect::from_center_size(Pos2::new(x, o.y + h / 2.0), vec2(2.0, 2.0));
                    ui.scroll_to_rect(r, Some(egui::Align::Center));
                }
            });
        });

        drop(e); // Dosya diyalogları ses motorunu kilitlemesin

        let filter = ["mp3", "wav", "flac", "ogg", "m4a", "aac", "m3u", "m3u8"];
        if add {
            if let Some(f) = rfd::FileDialog::new().add_filter("Ses", &filter).pick_files() {
                self.load(f, None);
            }
        }
        if let Some(p) = pad_load {
            if let Some(f) = rfd::FileDialog::new().add_filter("Ses", &filter).pick_file() {
                self.load(vec![f], Some(p));
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let eng = Arc::new(Mutex::new(Engine::new()));
    let (stream, msg) = match start(eng.clone()) {
        Ok(s) => (Some(s), String::new()),
        Err(e) => (None, format!("Ses: {e}")),
    };
    let (tx, rx) = mpsc::channel();
    let icon = load_icon();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 780.0])
            .with_min_inner_size([1000.0, 600.0])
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
            Ok(Box::new(App { eng, _stream: stream, tx, rx, msg, follow: true, logo }))
        }),
    )
}
