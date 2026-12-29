//! Playford's logo, drawn from the brand's own SVG files (`assets/logo`, copied
//! from `playford-brand/logo` in the website's repository) in their own colours.
//! Their paths are straight lines only, so they are read here and filled with the
//! tessellator the score uses, and no SVG library is needed.
//!
//! The brand guide picks the version by height: the full logo (the P, the f and
//! the staff) from 64 pixels, the compact one (P and f) from 24, the small one
//! (the P) below that; each with a quarter of its height clear around it.

use eframe::egui::{self, Color32, Mesh, Pos2, Vec2};
use lyon_tessellation::geom::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};

const FILES: [(&str, &str); 3] = [
    (
        include_str!("../assets/logo/playford-full-light.svg"),
        include_str!("../assets/logo/playford-full-dark.svg"),
    ),
    (
        include_str!("../assets/logo/playford-compact-light.svg"),
        include_str!("../assets/logo/playford-compact-dark.svg"),
    ),
    (
        include_str!("../assets/logo/playford-small-light.svg"),
        include_str!("../assets/logo/playford-small-dark.svg"),
    ),
];

/// The window's icon, the full logo on ivory (made by `assets/icons/make.py`,
/// with the icons for each platform).
#[cfg(not(target_os = "macos"))]
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icons/window.png");
/// On macOS, the icon in the macOS shape: a rounded square with room around it,
/// as the Dock shows it.
#[cfg(target_os = "macos")]
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icons/window-macos.png");

/// The app's ID, which names its icon and desktop file on Linux.
pub const APP_ID: &str = "app.playford.Playford";

/// One version of the logo in one theme: filled shapes in a unit square.
struct Drawn {
    parts: Vec<(Color32, VertexBuffers<[f32; 2], u32>)>,
}

/// The logo in each version and theme, tessellated once.
pub struct Logo {
    /// Full, compact, small; light then dark.
    drawn: Vec<[Drawn; 2]>,
}

impl Logo {
    pub fn new() -> Logo {
        Logo {
            drawn: FILES
                .iter()
                .map(|(light, dark)| [read(light), read(dark)])
                .collect(),
        }
    }

    /// Draws the logo `height` pixels tall with its top left at `at`, in the
    /// version the guide gives for that height and the theme's colours. The
    /// clear space is the caller's to leave.
    pub fn paint(&self, painter: &egui::Painter, at: Pos2, height: f32, dark: bool) {
        let version = if height >= 64.0 {
            0
        } else if height >= 24.0 {
            1
        } else {
            2
        };
        let drawn = &self.drawn[version][usize::from(dark)];
        let mut mesh = Mesh::default();
        for (colour, tris) in &drawn.parts {
            let base = mesh.vertices.len() as u32;
            for v in &tris.vertices {
                mesh.colored_vertex(at + Vec2::new(v[0], v[1]) * height, *colour);
            }
            mesh.indices.extend(tris.indices.iter().map(|i| i + base));
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    /// Takes room for the logo `height` pixels tall, with the guide's clear space
    /// around it, and draws it there. It is decorative: the name beside it says
    /// what it is, so it has no label of its own.
    pub fn show(&self, ui: &mut egui::Ui, height: f32) -> egui::Response {
        let clear = height / 4.0;
        let (rect, r) =
            ui.allocate_exact_size(Vec2::splat(height + 2.0 * clear), egui::Sense::hover());
        if ui.is_rect_visible(rect) {
            let dark = ui.visuals().dark_mode;
            self.paint(ui.painter(), rect.min + Vec2::splat(clear), height, dark);
        }
        r
    }
}

/// The filled paths of one of the logo's SVG files, scaled to a unit square.
fn read(svg: &str) -> Drawn {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!(" {name}=\"");
        let i = tag.find(&key)? + key.len();
        let j = tag[i..].find('"')? + i;
        Some(tag[i..j].to_string())
    };
    let svg_tag = &svg[..svg.find('>').expect("an svg tag")];
    let view: Vec<f32> = attr(svg_tag, "viewBox")
        .expect("a viewBox")
        .split_whitespace()
        .map(|n| n.parse().expect("a number"))
        .collect();
    let (x0, y0, size) = (view[0], view[1], view[2].max(view[3]));
    let mut parts = Vec::new();
    for tag in svg.split("<path").skip(1) {
        let tag = &tag[..tag.find("/>").expect("a closed path")];
        let fill = attr(tag, "fill").expect("a fill");
        let hex = u32::from_str_radix(fill.trim_start_matches('#'), 16).expect("a colour");
        let colour = Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        let d = attr(tag, "d").expect("a path");
        // Commands and numbers, apart: M x y, L x y (or more pairs), Z.
        let spaced: String = d
            .chars()
            .flat_map(|c| {
                if c.is_ascii_alphabetic() {
                    vec![' ', c, ' ']
                } else if c == ',' {
                    vec![' ']
                } else {
                    vec![c]
                }
            })
            .collect();
        let mut b = Path::builder();
        let mut open = false;
        let mut command = "";
        let mut x = None;
        for token in spaced.split_whitespace() {
            if token.chars().all(|c| c.is_ascii_alphabetic()) {
                command = token;
                if matches!(command, "Z" | "z") && open {
                    b.end(true);
                    open = false;
                }
                continue;
            }
            let n: f32 = token.parse().expect("a number");
            let Some(px) = x.take() else {
                x = Some(n);
                continue;
            };
            let p = point((px - x0) / size, (n - y0) / size);
            if command == "M" || !open {
                if open {
                    b.end(true);
                }
                b.begin(p);
                open = true;
                // Pairs after an M are lines.
                command = "L";
            } else {
                b.line_to(p);
            }
        }
        if open {
            b.end(true);
        }
        let path = b.build();
        let mut tris: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
        FillTessellator::new()
            .tessellate_path(
                &path,
                &FillOptions::tolerance(0.0005).with_fill_rule(FillRule::EvenOdd),
                &mut BuffersBuilder::new(&mut tris, |v: FillVertex| v.position().to_array()),
            )
            .expect("the logo tessellates");
        parts.push((colour, tris));
    }
    Drawn { parts }
}

impl Default for Logo {
    fn default() -> Self {
        Logo::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_version_is_read_in_its_colours() {
        let logo = Logo::new();
        let colours = |v: usize, dark: bool| -> Vec<Color32> {
            logo.drawn[v][usize::from(dark)]
                .parts
                .iter()
                .map(|p| p.0)
                .collect()
        };
        use crate::theme::*;
        // The full logo: the P and f in ink or ivory, the staff in madder.
        assert_eq!(colours(0, false), [INK, MADDER]);
        assert_eq!(colours(0, true), [IVORY, LIGHT_MADDER]);
        assert_eq!(colours(2, false), [INK]);
        for v in &logo.drawn {
            for d in v {
                for (_, tris) in &d.parts {
                    assert!(!tris.indices.is_empty());
                    // In the unit square.
                    assert!(
                        tris.vertices
                            .iter()
                            .all(|p| p.iter().all(|c| (-0.01..=1.01).contains(c)))
                    );
                }
            }
        }
    }
}
