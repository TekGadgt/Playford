//! SoundFont 3 unpacking: a one-sample SoundFont 3 kept with the tests, and (when
//! asked) the whole of MuseScore General checked against its SoundFont 2. MuseScore
//! General comes as `MuseScore_General.sf3` and `MuseScore_General.sf2`
//! (from <https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/>); the
//! files are large, so this runs only when asked:
//! `PLAYFORD_SF3=…/MuseScore_General.sf3 PLAYFORD_SF2=…/MuseScore_General.sf2 \
//!  cargo test --release -p playford-audio --test sf3 -- --ignored --nocapture`
#![cfg(feature = "synth")]

use std::io::Read;
use std::time::Instant;

use playford_audio::{Sounds, sf3};

/// A sample header: name, start, end, loop start, loop end, the rest as bytes.
type Header = (Vec<u8>, u32, u32, u32, u32, Vec<u8>);

/// The sample headers and the `smpl` data of a SoundFont 2.
fn parse(b: &[u8]) -> (Vec<Header>, &[u8]) {
    let (mut shdr, mut smpl) = (None, None);
    let mut walk = |from: usize, to: usize, nested: bool| {
        let mut at = from;
        let mut lists = vec![];
        while at + 8 <= to {
            let id = &b[at..at + 4];
            let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
            let o = at + 8;
            match id {
                b"LIST" if !nested => lists.push((o + 4, o + n)),
                b"shdr" => shdr = Some(&b[o..o + n]),
                b"smpl" => smpl = Some(&b[o..o + n]),
                _ => {}
            }
            at = o + n + (n & 1);
        }
        lists
    };
    for (from, to) in walk(12, b.len(), false) {
        walk(from, to, true);
    }
    let u = |r: &[u8], i: usize| u32::from_le_bytes(r[i..i + 4].try_into().unwrap());
    let headers = shdr
        .unwrap()
        .as_chunks::<46>()
        .0
        .iter()
        .map(|r| {
            (
                r[..20].to_vec(),
                u(r, 20),
                u(r, 24),
                u(r, 28),
                u(r, 32),
                r[36..46].to_vec(),
            )
        })
        .collect();
    (headers, smpl.unwrap())
}

fn frames(smpl: &[u8], from: u32, to: u32) -> Vec<f64> {
    smpl[from as usize * 2..to as usize * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| f64::from(i16::from_le_bytes(c)))
        .collect()
}

#[test]
#[ignore = "needs PLAYFORD_SF3 and PLAYFORD_SF2, MuseScore General both ways"]
fn an_sf3_unpacks_to_the_sf2_it_was_made_from() {
    let sf3_path = std::env::var_os("PLAYFORD_SF3").expect("PLAYFORD_SF3");
    let sf2_path = std::env::var_os("PLAYFORD_SF2").expect("PLAYFORD_SF2");
    let packed = std::fs::read(&sf3_path).unwrap();
    let original = std::fs::read(&sf2_path).unwrap();
    assert!(sf3::is_sf3(&packed));
    assert!(!sf3::is_sf3(&original));

    let started = Instant::now();
    let mut unpacked = Vec::new();
    sf3::unpack(&packed)
        .unwrap()
        .read_to_end(&mut unpacked)
        .unwrap();
    eprintln!("unpacked in {:?}", started.elapsed());

    let (ours, our_smpl) = parse(&unpacked);
    let (theirs, their_smpl) = parse(&original);
    assert_eq!(ours.len(), theirs.len());
    let mut worst = (0.0, String::new());
    for (a, b) in ours.iter().zip(&theirs).take(ours.len() - 1) {
        let name = String::from_utf8_lossy(&a.0)
            .trim_end_matches('\0')
            .to_string();
        assert_eq!(a.0, b.0, "names");
        // Same length, same loop points from the start, same pitch, link and type.
        assert_eq!(a.2 - a.1, b.2 - b.1, "{name}: length");
        assert_eq!(a.3 - a.1, b.3 - b.1, "{name}: loop start");
        assert_eq!(a.4 - a.1, b.4 - b.1, "{name}: loop end");
        // The sample link is left out: MuseScore's .sf3 drops some of the links
        // between a stereo pair's halves, which the synth does not use.
        assert_eq!(a.5[..6], b.5[..6], "{name}: rate and pitch");
        assert_eq!(a.5[8..], b.5[8..], "{name}: type");
        // Lossy, but the same sound: the difference is small beside the signal.
        let x = frames(our_smpl, a.1, a.2);
        let y = frames(their_smpl, b.1, b.2);
        let signal: f64 = y.iter().map(|v| v * v).sum();
        let noise: f64 = x.iter().zip(&y).map(|(p, q)| (p - q) * (p - q)).sum();
        if signal > 0.0 {
            let ratio = noise / signal;
            if ratio > worst.0 {
                worst = (ratio, name.clone());
            }
            assert!(ratio < 0.05, "{name}: noise {ratio:.4} of the signal");
        }
    }
    eprintln!("worst sample: {} at {:.5} of its signal", worst.1, worst.0);

    let started = Instant::now();
    Sounds::load(sf3_path.as_ref()).unwrap();
    eprintln!("loaded the .sf3 in {:?}", started.elapsed());
}

const SINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sine.sf3");

#[test]
fn a_one_sample_sf3_unpacks_and_loads() {
    let packed = std::fs::read(SINE).unwrap();
    assert!(sf3::is_sf3(&packed));
    let mut unpacked = Vec::new();
    sf3::unpack(&packed)
        .unwrap()
        .read_to_end(&mut unpacked)
        .unwrap();
    assert!(!sf3::is_sf3(&unpacked), "now a SoundFont 2");
    let (headers, smpl) = parse(&unpacked);
    assert_eq!(headers.len(), 2, "the sample and the terminal header");
    let (name, start, end, loop_start, loop_end, rest) = &headers[0];
    assert_eq!(&name[..10], b"Sine-750Hz");
    // Loop points that counted from the sample's start are now absolute.
    assert_eq!((*start, *loop_start, *loop_end), (0, 32, 96));
    // Type 1 (mono), no longer marked as Ogg Vorbis.
    assert_eq!(rest[8..], [1, 0]);
    // 46 silent frames follow the sample, and the terminal header comes after them.
    assert_eq!(headers[1].1, end + 46);
    assert_eq!(smpl.len(), (*end as usize + 46) * 2);
    // A 750 Hz sine at 48 kHz crosses zero going up once every 64 frames.
    let x = frames(smpl, 0, *end);
    let ups = x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    let expected = x.len() as f64 / 64.0;
    assert!(
        (ups as f64 - expected).abs() <= 2.0,
        "{ups} cycles in {} frames",
        x.len()
    );
    // And the synth reads it.
    Sounds::load(SINE.as_ref()).unwrap();
}

#[test]
fn an_sf2_is_not_taken_for_an_sf3_and_a_damaged_file_is_refused() {
    assert!(!sf3::is_sf3(b"RIFF\0\0\0\0sfbk"));
    let packed = std::fs::read(SINE).unwrap();
    for cut in [0, 11, 40, 200, packed.len() - 300] {
        let _ = sf3::unpack(&packed[..cut]).map(|mut r| r.read_to_end(&mut Vec::new()));
    }
    let mut garbled = packed.clone();
    let smpl = garbled.windows(4).position(|w| w == b"smpl").unwrap() + 8;
    garbled[smpl..smpl + 64].fill(0x55);
    assert!(
        sf3::unpack(&garbled).is_err(),
        "a sample that is not Ogg Vorbis"
    );
}
