//! egui prototype: the score drawn as one tessellated mesh in a scroll area, a caret
//! moved by keys and clicks, a command line, and every move announced through an
//! AccessKit live region while the score keeps focus.

use std::time::Instant;

use eframe::egui::{
    self, Color32, Event, EventFilter, Key, Mesh, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Vec2, accesskit,
};
use playford_core::{Document, Move};
use scene::{Glyphs, Reader, Scene};

struct App {
    doc: Document,
    scene: Scene,
    mesh: scene::Mesh,
    reader: Reader,
    said: String,
    zoom: f32,
    cmd: String,
    focus_score: bool,
    follow: bool,
    paint_us: u128,
    frames: u64,
    /// SPIKE_BENCH: step through the score a note a frame, then report and quit.
    bench: Option<(Instant, u128, f64)>,
}

fn main() -> eframe::Result {
    let bars = std::env::var("SPIKE_BARS").ok().and_then(|b| b.parse().ok()).unwrap_or(200);
    let t = Instant::now();
    let doc = scene::load(&scene::test_score_ptf(bars));
    let glyphs = Glyphs::load();
    let scene = Scene::layout(doc.score(), &glyphs);
    let mesh = scene::tessellate(&scene, &glyphs);
    eprintln!(
        "{bars} bars: {} glyphs, {} lines, {} triangles, prepared in {:?}",
        scene.glyphs.len(),
        scene.lines.len(),
        mesh.indices.len() / 3,
        t.elapsed()
    );
    let mut reader = Reader::new(doc.score());
    let said = reader.land(doc.score(), reader.at.unwrap());
    eframe::run_native(
        "Playford spike: egui",
        eframe::NativeOptions::default(),
        Box::new(move |_cc| {
            Ok(Box::new(App {
                doc,
                scene,
                mesh,
                reader,
                said,
                zoom: 9.0,
                cmd: String::new(),
                focus_score: true,
                follow: true,
                paint_us: 0,
                frames: 0,
                bench: std::env::var_os("SPIKE_BENCH").map(|_| (Instant::now(), 0, 0.0)),
            }))
        }),
    )
}

impl App {
    fn go(&mut self, m: Move) {
        self.said = self.reader.go(self.doc.score(), m);
        self.follow = true;
    }

    fn command(&mut self) {
        let words: Vec<&str> = self.cmd.split_whitespace().collect();
        let m = match words.as_slice() {
            ["next"] => Some(Move::Next),
            ["prev"] => Some(Move::Previous),
            ["next", "bar"] => Some(Move::NextBar),
            ["prev", "bar"] => Some(Move::PreviousBar),
            ["up"] => Some(Move::StaffUp),
            ["down"] => Some(Move::StaffDown),
            ["first"] => Some(Move::ScoreStart),
            ["last"] => Some(Move::ScoreEnd),
            ["where"] => {
                self.said = self.reader.full(self.doc.score());
                None
            }
            _ => {
                self.said = format!("unknown command: {}", self.cmd);
                None
            }
        };
        if let Some(m) = m {
            self.go(m);
        }
        self.cmd.clear();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some((start, paint, cpu)) = &mut self.bench {
            *paint += self.paint_us;
            *cpu += frame.info().cpu_usage.unwrap_or(0.0) as f64;
            if self.frames == 300 {
                let n = self.frames as f64;
                eprintln!(
                    "bench: {:.2} ms a frame on the clock (vsync on), {:.2} ms of CPU, {:.2} ms of it building the mesh",
                    start.elapsed().as_secs_f64() * 1000.0 / n,
                    *cpu * 1000.0 / n,
                    *paint as f64 / 1000.0 / n
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.said = self.reader.go(self.doc.score(), Move::Next);
                self.follow = true;
                ctx.request_repaint();
            }
        }
        egui::Panel::top("command").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Command:");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.cmd)
                        .hint_text("next, prev, next bar, up, down, where")
                        .desired_width(400.0),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.command();
                    self.focus_score = true;
                }
                if ui.input(|i| i.modifiers.command && i.key_pressed(Key::L)) {
                    r.request_focus();
                }
            });
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            let r = ui.label(&self.said);
            // The announcement: a polite live region, read without moving focus.
            let said = self.said.clone();
            ctx.accesskit_node_builder(r.id.with("live"), |n| {
                n.set_role(accesskit::Role::Status);
                n.set_live(accesskit::Live::Polite);
                n.set_label(said);
            });
            ui.label(format!(
                "paint {:.2} ms, zoom {:.1} px per staff space",
                self.paint_us as f64 / 1000.0,
                self.zoom
            ));
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                let sp = self.zoom;
                let size = Vec2::new(self.scene.width * sp, self.scene.height * sp);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click() | Sense::FOCUSABLE);
                let id = resp.id;
                if self.focus_score {
                    resp.request_focus();
                    self.focus_score = false;
                }
                if resp.clicked() {
                    resp.request_focus();
                    if let Some(p) = resp.interact_pointer_pos() {
                        let q = (p - rect.min) / sp;
                        if let Some(e) = self.scene.hit(q.x, q.y) {
                            self.said = self.reader.land(self.doc.score(), e);
                        }
                    }
                }
                if resp.has_focus() {
                    ctx.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            id,
                            EventFilter {
                                horizontal_arrows: true,
                                vertical_arrows: true,
                                ..Default::default()
                            },
                        )
                    });
                    let events = ui.input(|i| i.events.clone());
                    for ev in events {
                        let Event::Key { key, pressed: true, modifiers, .. } = ev else { continue };
                        let bar = modifiers.command;
                        match key {
                            Key::ArrowRight if bar => self.go(Move::NextBar),
                            Key::ArrowLeft if bar => self.go(Move::PreviousBar),
                            Key::ArrowRight => self.go(Move::Next),
                            Key::ArrowLeft => self.go(Move::Previous),
                            Key::ArrowUp => self.go(Move::StaffUp),
                            Key::ArrowDown => self.go(Move::StaffDown),
                            Key::Home if bar => self.go(Move::ScoreStart),
                            Key::End if bar => self.go(Move::ScoreEnd),
                            Key::Home => self.go(Move::BarStart),
                            Key::End => self.go(Move::BarEnd),
                            Key::W => self.said = self.reader.full(self.doc.score()),
                            Key::Equals | Key::Plus => self.zoom = (self.zoom * 1.25).min(60.0),
                            Key::Minus => self.zoom = (self.zoom / 1.25).max(3.0),
                            _ => {}
                        }
                    }
                }
                // The score as one accessible node: a document whose value is where the
                // caret is.
                let value = self.said.clone();
                ctx.accesskit_node_builder(id, |n| {
                    n.set_role(accesskit::Role::Document);
                    n.set_label("Score");
                    n.set_value(value);
                });

                let t = Instant::now();
                let mut mesh = Mesh::default();
                mesh.reserve_triangles(self.mesh.indices.len() / 3);
                mesh.reserve_vertices(self.mesh.vertices.len());
                for v in &self.mesh.vertices {
                    mesh.colored_vertex(rect.min + Vec2::new(v[0], v[1]) * sp, Color32::BLACK);
                }
                mesh.indices.extend_from_slice(&self.mesh.indices);
                ui.painter().add(Shape::mesh(mesh));
                if let Some(b) = self.reader.at.and_then(|e| self.scene.boxes.get(&e)) {
                    let r = Rect::from_min_max(
                        rect.min + Vec2::new(b.x0 - 0.3, b.y0 - 0.3) * sp,
                        rect.min + Vec2::new(b.x1 + 0.3, b.y1 + 0.3) * sp,
                    );
                    let color = if resp.has_focus() { Color32::from_rgb(20, 90, 220) } else { Color32::GRAY };
                    ui.painter().rect_stroke(r, 2.0, Stroke::new(2.0, color), StrokeKind::Outside);
                    if self.follow {
                        ui.scroll_to_rect(r.expand(40.0), None);
                        self.follow = false;
                    }
                }
                self.paint_us = t.elapsed().as_micros();
                self.frames += 1;
                let _ = Pos2::ZERO;
            });
        });
    }
}
