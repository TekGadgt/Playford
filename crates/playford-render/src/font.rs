//! A SMuFL music font: the outlines and sizes of the glyphs the layout uses, the few
//! anchors it reads from the font's metadata, and its engraving defaults.
//!
//! Everything is in staff spaces with y pointing down, from each glyph's origin.
//! SMuFL fonts are drawn at one em = four staff spaces.

use std::collections::HashMap;
use std::fmt;

use crate::display::Rect;

/// A path command, in staff spaces from the glyph's origin, y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// One glyph: its outline, the box its ink fills, and its anchors by SMuFL name
/// (`stemUpSE`, ...).
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub name: &'static str,
    pub outline: Vec<Cmd>,
    pub bounds: Rect,
    pub anchors: HashMap<String, (f32, f32)>,
}

/// Line thicknesses and spacings from the font's `engravingDefaults`, in staff spaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Defaults {
    pub staff_line: f32,
    pub stem: f32,
    pub beam: f32,
    pub beam_spacing: f32,
    pub leger_line: f32,
    pub leger_extension: f32,
    pub thin_barline: f32,
    pub thick_barline: f32,
    pub barline_separation: f32,
    pub slur_midpoint: f32,
    pub tie_midpoint: f32,
    pub tuplet_bracket: f32,
}

impl Default for Defaults {
    /// SMuFL's suggested values, for a font whose metadata leaves some out.
    fn default() -> Defaults {
        Defaults {
            staff_line: 0.13,
            stem: 0.12,
            beam: 0.5,
            beam_spacing: 0.25,
            leger_line: 0.16,
            leger_extension: 0.4,
            thin_barline: 0.16,
            thick_barline: 0.5,
            barline_separation: 0.4,
            slur_midpoint: 0.22,
            tie_midpoint: 0.22,
            tuplet_bracket: 0.16,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontError(pub String);

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FontError {}

/// A SMuFL font, loaded for the glyphs Playford draws.
#[derive(Clone, Debug)]
pub struct Font {
    glyphs: HashMap<char, Glyph>,
    pub defaults: Defaults,
}

#[cfg(feature = "bravura")]
const BRAVURA_OTF: &[u8] = include_bytes!("../assets/Bravura.otf");
#[cfg(feature = "bravura")]
const BRAVURA_JSON: &str = include_str!("../assets/Bravura.json");

impl Font {
    /// Bravura, the SMuFL reference font by Steinberg (SIL Open Font License 1.1).
    #[cfg(feature = "bravura")]
    pub fn bravura() -> Font {
        Font::new(BRAVURA_OTF, BRAVURA_JSON).expect("the bundled Bravura loads")
    }

    /// Loads a SMuFL font from its OpenType bytes and its metadata JSON (the
    /// `<font>.json` or `<font>_metadata.json` SMuFL fonts ship with).
    pub fn new(otf: &[u8], metadata: &str) -> Result<Font, FontError> {
        let face = ttf_parser::Face::parse(otf, 0)
            .map_err(|e| FontError(format!("the font does not load: {e}")))?;
        let meta: serde_json::Value = serde_json::from_str(metadata)
            .map_err(|e| FontError(format!("the font's metadata is not JSON: {e}")))?;
        let unit = 4.0 / f32::from(face.units_per_em());
        let anchors = meta.get("glyphsWithAnchors");
        let mut glyphs = HashMap::new();
        for &(name, ch) in crate::glyphs::ALL {
            let Some(id) = face.glyph_index(ch) else {
                continue;
            };
            let mut b = Builder { unit, cmds: vec![] };
            let bounds = face
                .outline_glyph(id, &mut b)
                .map(|bb| Rect {
                    x0: f32::from(bb.x_min) * unit,
                    y0: -f32::from(bb.y_max) * unit,
                    x1: f32::from(bb.x_max) * unit,
                    y1: -f32::from(bb.y_min) * unit,
                })
                .unwrap_or_default();
            let anchors = anchors
                .and_then(|a| a.get(name))
                .and_then(|a| a.as_object())
                .map(|a| {
                    a.iter()
                        .filter_map(|(k, v)| {
                            let x = v.get(0)?.as_f64()? as f32;
                            let y = v.get(1)?.as_f64()? as f32;
                            Some((k.clone(), (x, -y)))
                        })
                        .collect()
                })
                .unwrap_or_default();
            glyphs.insert(
                ch,
                Glyph {
                    name,
                    outline: b.cmds,
                    bounds,
                    anchors,
                },
            );
        }
        if !glyphs.contains_key(&crate::glyphs::NOTEHEAD_BLACK) {
            return Err(FontError("the font has no SMuFL noteheads".into()));
        }
        let mut defaults = Defaults::default();
        if let Some(d) = meta.get("engravingDefaults") {
            let get = |k: &str, v: &mut f32| {
                if let Some(x) = d.get(k).and_then(|x| x.as_f64()) {
                    *v = x as f32;
                }
            };
            get("staffLineThickness", &mut defaults.staff_line);
            get("stemThickness", &mut defaults.stem);
            get("beamThickness", &mut defaults.beam);
            get("beamSpacing", &mut defaults.beam_spacing);
            get("legerLineThickness", &mut defaults.leger_line);
            get("legerLineExtension", &mut defaults.leger_extension);
            get("thinBarlineThickness", &mut defaults.thin_barline);
            get("thickBarlineThickness", &mut defaults.thick_barline);
            get("barlineSeparation", &mut defaults.barline_separation);
            get("slurMidpointThickness", &mut defaults.slur_midpoint);
            get("tieMidpointThickness", &mut defaults.tie_midpoint);
            get("tupletBracketThickness", &mut defaults.tuplet_bracket);
        }
        Ok(Font { glyphs, defaults })
    }

    pub fn glyph(&self, ch: char) -> Option<&Glyph> {
        self.glyphs.get(&ch)
    }

    /// The box a glyph's ink fills, or an empty box at the origin.
    pub fn bounds(&self, ch: char) -> Rect {
        self.glyphs.get(&ch).map(|g| g.bounds).unwrap_or_default()
    }

    /// A glyph's width (its ink's right edge).
    pub fn width(&self, ch: char) -> f32 {
        self.bounds(ch).x1
    }

    pub fn anchor(&self, ch: char, name: &str) -> Option<(f32, f32)> {
        self.glyphs.get(&ch)?.anchors.get(name).copied()
    }

    /// The SMuFL name of a glyph the font has, such as `noteheadBlack`.
    pub fn name(&self, ch: char) -> Option<&'static str> {
        self.glyphs.get(&ch).map(|g| g.name)
    }
}

/// Collects a glyph's outline, scaled by `unit` and with y turned down.
pub(crate) struct Builder {
    pub(crate) unit: f32,
    pub(crate) cmds: Vec<Cmd>,
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        let u = self.unit;
        self.cmds.push(Cmd::Move(x * u, -y * u));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let u = self.unit;
        self.cmds.push(Cmd::Line(x * u, -y * u));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let u = self.unit;
        self.cmds.push(Cmd::Quad(x1 * u, -y1 * u, x * u, -y * u));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let u = self.unit;
        self.cmds
            .push(Cmd::Cubic(x1 * u, -y1 * u, x2 * u, -y2 * u, x * u, -y * u));
    }
    fn close(&mut self) {
        self.cmds.push(Cmd::Close);
    }
}
