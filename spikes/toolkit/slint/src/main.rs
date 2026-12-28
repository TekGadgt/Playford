//! Slint prototype: the score as one `Path` element per glyph and a rectangle per
//! line inside a Flickable, a FocusScope for the caret's keys, a command line, and
//! every move announced through a polite live region.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use playford_core::{Document, Move};
use scene::{Cmd, Glyphs, Reader, Scene};
use slint::{ModelRc, SharedString, VecModel};

slint::include_modules!();

struct State {
    doc: Document,
    scene: Scene,
    reader: Reader,
}

fn path_data(cmds: &[Cmd]) -> String {
    let mut d = String::new();
    for c in cmds {
        d += &match *c {
            Cmd::Move(x, y) => format!("M{x} {y} "),
            Cmd::Line(x, y) => format!("L{x} {y} "),
            Cmd::Quad(a, b, x, y) => format!("Q{a} {b} {x} {y} "),
            Cmd::Cubic(a, b, c, e, x, y) => format!("C{a} {b} {c} {e} {x} {y} "),
            Cmd::Close => "Z ".into(),
        };
    }
    d
}

fn show(app: &App, st: &State, said: String) {
    app.set_said(said.into());
    if let Some(b) = st.reader.at.and_then(|e| st.scene.boxes.get(&e)) {
        app.set_caret_x(b.x0);
        app.set_caret_y(b.y0);
        app.set_caret_w(b.x1 - b.x0);
        app.set_caret_h(b.y1 - b.y0);
        app.invoke_follow();
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let bars = std::env::var("SPIKE_BARS").ok().and_then(|b| b.parse().ok()).unwrap_or(200);
    let t = Instant::now();
    let doc = scene::load(&scene::test_score_ptf(bars));
    let glyphs = Glyphs::load();
    let scene = Scene::layout(doc.score(), &glyphs);
    let data: std::collections::HashMap<char, SharedString> = glyphs
        .paths
        .iter()
        .map(|(c, p)| (*c, path_data(p).into()))
        .collect();
    let gl: Vec<Glyph> = scene
        .glyphs
        .iter()
        .filter_map(|p| {
            let b = glyphs.bounds.get(&p.ch)?;
            Some(Glyph {
                x: p.x + b.x0,
                y: p.y + b.y0,
                w: b.x1 - b.x0,
                h: b.y1 - b.y0,
                vx: b.x0,
                vy: b.y0,
                d: data[&p.ch].clone(),
            })
        })
        .collect();
    let bl: Vec<Bar> = scene
        .lines
        .iter()
        .map(|l| Bar {
            x: l.x0.min(l.x1) - if l.x0 == l.x1 { l.width / 2.0 } else { 0.0 },
            y: l.y0.min(l.y1) - if l.y0 == l.y1 { l.width / 2.0 } else { 0.0 },
            w: if l.x0 == l.x1 { l.width } else { (l.x1 - l.x0).abs() },
            h: if l.y0 == l.y1 { l.width } else { (l.y1 - l.y0).abs() },
        })
        .collect();
    eprintln!(
        "{bars} bars: {} glyph paths, {} rectangles, prepared in {:?}",
        gl.len(),
        bl.len(),
        t.elapsed()
    );

    let app = App::new()?;
    app.set_glyphs(ModelRc::new(VecModel::from(gl)));
    app.set_bars(ModelRc::new(VecModel::from(bl)));
    app.set_score_width(scene.width);
    app.set_score_height(scene.height);
    let mut reader = Reader::new(doc.score());
    let first = reader.land(doc.score(), reader.at.unwrap());
    let st = Rc::new(RefCell::new(State { doc, scene, reader }));
    show(&app, &st.borrow(), first);

    let weak = app.as_weak();
    let s = st.clone();
    app.on_key(move |text, bar| {
        let app = weak.unwrap();
        let mut st = s.borrow_mut();
        use slint::platform::Key;
        let k = text.chars().next().unwrap_or('\0');
        let m = if k == char::from(Key::RightArrow) {
            Some(if bar { Move::NextBar } else { Move::Next })
        } else if k == char::from(Key::LeftArrow) {
            Some(if bar { Move::PreviousBar } else { Move::Previous })
        } else if k == char::from(Key::UpArrow) {
            Some(Move::StaffUp)
        } else if k == char::from(Key::DownArrow) {
            Some(Move::StaffDown)
        } else if k == char::from(Key::Home) {
            Some(if bar { Move::ScoreStart } else { Move::BarStart })
        } else if k == char::from(Key::End) {
            Some(if bar { Move::ScoreEnd } else { Move::BarEnd })
        } else {
            None
        };
        if let Some(m) = m {
            let State { doc, reader, .. } = &mut *st;
            let said = reader.go(doc.score(), m);
            show(&app, &st, said);
            return true;
        }
        if text == "w" {
            let said = st.reader.full(st.doc.score());
            show(&app, &st, said);
            return true;
        }
        false
    });

    let weak = app.as_weak();
    let s = st.clone();
    app.on_clicked(move |x, y| {
        let app = weak.unwrap();
        let mut st = s.borrow_mut();
        if let Some(e) = st.scene.hit(x, y) {
            let State { doc, reader, .. } = &mut *st;
            let said = reader.land(doc.score(), e);
            show(&app, &st, said);
        }
    });

    let weak = app.as_weak();
    let s = st.clone();
    app.on_command(move |cmd| {
        let app = weak.unwrap();
        let mut st = s.borrow_mut();
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let m = match words.as_slice() {
            ["next"] => Some(Move::Next),
            ["prev"] => Some(Move::Previous),
            ["next", "bar"] => Some(Move::NextBar),
            ["prev", "bar"] => Some(Move::PreviousBar),
            ["up"] => Some(Move::StaffUp),
            ["down"] => Some(Move::StaffDown),
            ["first"] => Some(Move::ScoreStart),
            ["last"] => Some(Move::ScoreEnd),
            _ => None,
        };
        let said = match (m, words.as_slice()) {
            (Some(m), _) => {
                let State { doc, reader, .. } = &mut *st;
                reader.go(doc.score(), m)
            }
            (None, ["where"]) => st.reader.full(st.doc.score()),
            _ => format!("unknown command: {cmd}"),
        };
        show(&app, &st, said);
    });

    // Time spent rendering each frame, between the renderer's before and after hooks.
    let render = Rc::new(RefCell::new((None::<Instant>, Duration::ZERO, 0u32)));
    let r = render.clone();
    app.window()
        .set_rendering_notifier(move |state, _| {
            let mut r = r.borrow_mut();
            match state {
                slint::RenderingState::BeforeRendering => r.0 = Some(Instant::now()),
                slint::RenderingState::AfterRendering => {
                    if let Some(t) = r.0.take() {
                        r.1 += t.elapsed();
                        r.2 += 1;
                    }
                }
                _ => {}
            }
        })
        .ok();

    let timer = slint::Timer::default();
    if std::env::var_os("SPIKE_BENCH").is_some() {
        let weak = app.as_weak();
        let s = st.clone();
        let start = Instant::now();
        let steps = Rc::new(RefCell::new(0u32));
        let render = render.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(1), move || {
            let app = weak.unwrap();
            let mut n = steps.borrow_mut();
            *n += 1;
            if *n > 300 {
                let r = render.borrow();
                eprintln!(
                    "bench: {:.2} ms a step on the clock, {} frames rendered, {:.2} ms rendering each",
                    start.elapsed().as_secs_f64() * 1000.0 / 300.0,
                    r.2,
                    r.1.as_secs_f64() * 1000.0 / r.2.max(1) as f64
                );
                let _ = slint::quit_event_loop();
                return;
            }
            let mut st = s.borrow_mut();
            let State { doc, reader, .. } = &mut *st;
            let said = reader.go(doc.score(), Move::Next);
            show(&app, &st, said);
        });
    }
    app.invoke_focus_score();
    app.set_stats(format!("{bars} bars").into());
    app.run()
}
