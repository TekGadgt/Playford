//! Spelling a sounding pitch (a MIDI key) as a written one, for MIDI step entry.
//!
//! The chord in force comes first: a key that is one of its tones takes the chord's
//! spelling, so over D7 the black key between F and G is F♯. Otherwise the key
//! decides: of the names for the pitch class, the one nearest the key on the line of
//! fifths. The centre is a little sharp of the tonic in major, so a chromatic note
//! between the fourth and fifth is the raised fourth (F♯ in C) and the one between
//! the fifth and sixth the lowered sixth (A♭ in C); in minor it sits further sharp,
//! so the raised sixth and seventh of the melodic and harmonic forms win (F♯ and G♯
//! in A minor).

use playford_core::{KeySignature, Mode, SpelledPitch};

use crate::PitchName;

/// A MIDI key spelled in a key, preferring the tones of `chord` when it has them.
pub fn spell(midi: u8, key: KeySignature, chord: &[PitchName]) -> SpelledPitch {
    let pc = midi % 12;
    let name = chord
        .iter()
        .copied()
        .find(|n| n.pitch_class() == pc)
        .unwrap_or_else(|| in_key(pc, key));
    // The octave that puts this name on this key.
    let c4 = SpelledPitch::new(name.step, name.alter, 4).midi();
    let octave = 4 + (i32::from(midi) - c4).div_euclid(12);
    SpelledPitch::new(name.step, name.alter, octave as i8)
}

/// The name of a pitch class nearest the key on the line of fifths.
fn in_key(pc: u8, key: KeySignature) -> PitchName {
    let fifths = i32::from(key.fifths);
    // In tenths of a fifth, to keep it in integers: major 1.5 sharp of the
    // tonic, minor (whose signature is its relative major's) 2.9.
    let centre = 10 * fifths
        + if key.mode == Some(Mode::Minor) {
            29
        } else {
            15
        };
    // The names of a pitch class are twelve fifths apart; the nearest is within six.
    (-30..=30)
        .map(PitchName::from_fifths)
        .filter(|n| n.pitch_class() == pc)
        .min_by_key(|n| (10 * n.fifths() - centre).abs())
        .expect("every pitch class has a name near the key")
}

#[cfg(test)]
mod tests {
    use super::*;
    use playford_core::Step;

    fn key(fifths: i8, minor: bool) -> KeySignature {
        KeySignature {
            fifths,
            mode: Some(if minor { Mode::Minor } else { Mode::Major }),
        }
    }

    fn spelled(midi: u8, k: KeySignature) -> String {
        spell(midi, k, &[]).to_string()
    }

    #[test]
    fn white_and_black_keys_are_spelled_by_the_key() {
        let c = key(0, false);
        let names: Vec<String> = (60..72).map(|m| spelled(m, c)).collect();
        assert_eq!(
            names,
            [
                "C4", "C#4", "D4", "Eb4", "E4", "F4", "F#4", "G4", "Ab4", "A4", "Bb4", "B4"
            ]
        );
        // E-flat major: every flat of its scale, and the leading tone D natural.
        let eb = key(-3, false);
        assert_eq!(spelled(63, eb), "Eb4");
        assert_eq!(spelled(68, eb), "Ab4");
        assert_eq!(spelled(70, eb), "Bb4");
        assert_eq!(spelled(62, eb), "D4");
        // F-sharp major's E sharp, and C-flat major's F flat.
        assert_eq!(spelled(65, key(6, false)), "E#4");
        assert_eq!(spelled(64, key(-7, false)), "Fb4");
    }

    #[test]
    fn minor_keys_raise_their_sixth_and_seventh() {
        let a = key(0, true);
        assert_eq!(spelled(68, a), "G#4");
        assert_eq!(spelled(66, a), "F#4");
        // C minor: B natural, A natural, and its own E flat.
        let c = key(-3, true);
        assert_eq!(spelled(71, c), "B4");
        assert_eq!(spelled(69, c), "A4");
        assert_eq!(spelled(63, c), "Eb4");
    }

    #[test]
    fn the_chord_in_force_spells_its_own_tones() {
        // In C major, A flat is the usual name; over E major, it is G sharp.
        let c = key(0, false);
        let e_major = [
            PitchName::new(Step::E, 0),
            PitchName::new(Step::G, 1),
            PitchName::new(Step::B, 0),
        ];
        assert_eq!(spell(68, c, &[]).to_string(), "Ab4");
        assert_eq!(spell(68, c, &e_major).to_string(), "G#4");
        // A key that is not a chord tone falls back to the key.
        assert_eq!(spell(70, c, &e_major).to_string(), "Bb4");
    }

    #[test]
    fn octaves_follow_the_spelling() {
        let c = key(0, false);
        // B sharp 3 and C flat 5 sit across the octave line from their keys.
        let b_sharp = [PitchName::new(Step::B, 1)];
        assert_eq!(spell(60, c, &b_sharp).to_string(), "B#3");
        let c_flat = [PitchName::new(Step::C, -1)];
        assert_eq!(spell(71, c, &c_flat).to_string(), "Cb5");
        for m in 0..=127 {
            assert_eq!(spell(m, c, &[]).midi(), i32::from(m), "{m}");
        }
    }
}
