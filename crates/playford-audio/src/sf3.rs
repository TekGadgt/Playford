//! SoundFont 3 (`.sf3`): a SoundFont 2 whose samples are compressed with Ogg
//! Vorbis, as MuseScore ships its General MIDI set. The synth reads only SoundFont
//! 2, so a `.sf3` is unpacked into one as it loads.
//!
//! The format, as MuseScore and FluidSynth write and read it: the version in
//! `ifil` is 3; a sample whose type has bit `0x10` set is an Ogg Vorbis stream (one
//! channel), and its `start` and `end` in `shdr` are byte offsets of that stream in
//! `smpl`, while its loop points count decoded frames from the sample's start
//! (in SoundFont 2 all four are absolute frame positions in `smpl`). Unpacking
//! decodes each stream, lays the samples end to end with the 46 silent frames
//! SoundFont 2 asks for after each, and rewrites `shdr` and `ifil` to match.
//! Samples are decoded on all the machine's cores.
//!
//! What a file unpacks to is capped at [`LIMIT`]. Not capped: the memory the Ogg
//! Vorbis decoder (lewton) takes for a stream's setup (its codebooks) before any
//! sound is decoded, which a hostile file could make large. The file is one the
//! musician chose, and the worst it can do is run the program out of memory; a
//! check of the setup header, or decoding in a separate process, would close it.

use std::io::Read;

/// The type bit that marks a sample as Ogg Vorbis.
const VORBIS: u16 = 0x10;
/// The silent frames SoundFont 2 asks for after each sample.
const GAP: usize = 46;
/// The size of a sample header in `shdr`.
const SHDR: usize = 46;
/// The most a SoundFont 3 may unpack to, its samples and the silence after each:
/// 1 GiB, five times MuseScore General's 200 MB. A damaged or hostile file whose
/// samples would decode to more (or that points many samples at one stream) is
/// refused, rather than filling memory.
pub const LIMIT: u64 = 1 << 30;

/// Whether these bytes (or their start) are a SoundFont 3.
pub fn is_sf3(bytes: &[u8]) -> bool {
    find(bytes, b"ifil").is_some_and(|(o, n)| n >= 2 && bytes[o] == 3)
}

/// Unpacks a SoundFont 3 into a reader of the SoundFont 2 it holds, which frees
/// each sample's memory as it is read past.
pub fn unpack(bytes: &[u8]) -> Result<impl Read + use<>, String> {
    unpack_within(bytes, LIMIT)
}

fn unpack_within(bytes: &[u8], limit: u64) -> Result<Pieces, String> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"sfbk" {
        return Err("not a SoundFont".into());
    }
    let list = |name: &[u8; 4]| {
        chunks(bytes, 12, bytes.len())
            .find(|&(id, o, n)| id == b"LIST" && n >= 4 && &bytes[o..o + 4] == name)
            .map(|(_, o, n)| (o + 4, o + n))
            .ok_or_else(|| format!("no {} list", String::from_utf8_lossy(name)))
    };
    let info = list(b"INFO")?;
    let sdta = list(b"sdta")?;
    let pdta = list(b"pdta")?;
    let (smpl, smpl_len) = chunks(bytes, sdta.0, sdta.1)
        .find(|c| c.0 == b"smpl")
        .map(|(_, o, n)| (o, n))
        .ok_or("no smpl chunk")?;
    let smpl = &bytes[smpl..smpl + smpl_len];
    let (shdr, shdr_len) = chunks(bytes, pdta.0, pdta.1)
        .find(|c| c.0 == b"shdr")
        .map(|(_, o, n)| (o, n))
        .ok_or("no shdr chunk")?;
    let mut headers: Vec<Header> = bytes[shdr..shdr + shdr_len]
        .as_chunks::<SHDR>()
        .0
        .iter()
        .map(|r| Header::read(r))
        .collect();
    // The last header is the terminal one ("EOS"), with no sample.
    let count = headers.len().saturating_sub(1);

    let decoded = decode_all(smpl, &headers[..count], limit)?;

    // Lay the samples out and point the headers at them. The budget keeps the
    // total in range; the checks are for certainty.
    let mut at = 0u32;
    let too_big = || "the unpacked SoundFont is too big".to_string();
    for (h, frames) in headers[..count].iter_mut().zip(&decoded) {
        let len = u32::try_from(frames.len() / 2).map_err(|_| too_big())?;
        let end = at.checked_add(len).ok_or_else(too_big)?;
        let next = end.checked_add(GAP as u32).ok_or_else(too_big)?;
        let (loop_start, loop_end) = if h.kind & VORBIS != 0 {
            (h.loop_start, h.loop_end)
        } else {
            (
                h.loop_start.saturating_sub(h.start),
                h.loop_end.saturating_sub(h.start),
            )
        };
        h.start = at;
        h.end = end;
        h.loop_start = at + loop_start.min(len);
        h.loop_end = at + loop_end.min(len);
        h.kind &= !VORBIS;
        at = next;
    }
    if let Some(eos) = headers.last_mut() {
        eos.start = at;
        eos.end = at;
        eos.loop_start = at;
        eos.loop_end = at;
    }

    // INFO, with the version set to 2.1.
    let mut info_body = Vec::with_capacity(info.1 - info.0);
    for (id, o, n) in chunks(bytes, info.0, info.1) {
        if id == b"ifil" {
            push_chunk(&mut info_body, b"ifil", &[2, 0, 1, 0]);
        } else {
            push_chunk(&mut info_body, id, &bytes[o..o + n]);
        }
    }
    // pdta, with the new headers.
    let mut pdta_body = Vec::with_capacity(pdta.1 - pdta.0);
    for (id, o, n) in chunks(bytes, pdta.0, pdta.1) {
        if id == b"shdr" {
            let mut out = Vec::with_capacity(n);
            for h in &headers {
                h.write(&mut out);
            }
            push_chunk(&mut pdta_body, b"shdr", &out);
        } else {
            push_chunk(&mut pdta_body, id, &bytes[o..o + n]);
        }
    }

    let smpl_bytes = at as usize * 2;
    let sdta_size = 4 + 8 + smpl_bytes;
    let riff_size = 4 + (8 + 4 + info_body.len()) + (8 + sdta_size) + (8 + 4 + pdta_body.len());

    let mut head = Vec::with_capacity(64 + info_body.len());
    head.extend_from_slice(b"RIFF");
    head.extend_from_slice(&size(riff_size)?.to_le_bytes());
    head.extend_from_slice(b"sfbk");
    list_header(&mut head, b"INFO", info_body.len())?;
    head.extend_from_slice(&info_body);
    list_header(&mut head, b"sdta", 8 + smpl_bytes)?;
    head.extend_from_slice(b"smpl");
    head.extend_from_slice(&size(smpl_bytes)?.to_le_bytes());

    let mut tail = Vec::with_capacity(12 + pdta_body.len());
    list_header(&mut tail, b"pdta", pdta_body.len())?;
    tail.extend_from_slice(&pdta_body);

    let mut parts = Vec::with_capacity(2 + 2 * decoded.len());
    parts.push(head);
    for frames in decoded {
        parts.push(frames);
        parts.push(vec![0; GAP * 2]);
    }
    parts.push(tail);
    Ok(Pieces {
        parts,
        part: 0,
        at: 0,
    })
}

/// A sample header from `shdr`, the name and fields the unpacking leaves alone kept
/// as bytes.
struct Header {
    name: [u8; 20],
    start: u32,
    end: u32,
    loop_start: u32,
    loop_end: u32,
    rest: [u8; 8],
    kind: u16,
}

impl Header {
    fn read(b: &[u8]) -> Header {
        let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let mut name = [0; 20];
        name.copy_from_slice(&b[..20]);
        let mut rest = [0; 8];
        rest.copy_from_slice(&b[36..44]);
        Header {
            name,
            start: u32_at(20),
            end: u32_at(24),
            loop_start: u32_at(28),
            loop_end: u32_at(32),
            rest,
            kind: u16::from_le_bytes([b[44], b[45]]),
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.name);
        for v in [self.start, self.end, self.loop_start, self.loop_end] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.rest);
        out.extend_from_slice(&self.kind.to_le_bytes());
    }
}

/// Each sample's frames as 16-bit little-endian bytes, decoded on every core.
fn decode_all(smpl: &[u8], headers: &[Header], limit: u64) -> Result<Vec<Vec<u8>>, String> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let used = Budget(std::sync::atomic::AtomicU64::new(0), limit);
    let mut out: Vec<Option<Result<Vec<u8>, String>>> = (0..headers.len()).map(|_| None).collect();
    let results = std::sync::Mutex::new(&mut out);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(h) = headers.get(i) else { break };
                    let r = decode(smpl, h, &used);
                    results.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r);
                }
            });
        }
    });
    out.into_iter()
        .zip(headers)
        .map(|(r, h)| {
            r.unwrap_or_else(|| Err("not decoded".into())).map_err(|e| {
                let name = String::from_utf8_lossy(&h.name);
                format!("sample \"{}\": {e}", name.trim_end_matches('\0'))
            })
        })
        .collect()
}

/// The bytes unpacked so far, by every thread, and the most there may be.
struct Budget(std::sync::atomic::AtomicU64, u64);

impl Budget {
    /// Counts `bytes` more, or refuses them past the limit.
    fn spend(&self, bytes: usize) -> Result<(), String> {
        let bytes = bytes as u64;
        let before = self
            .0
            .fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
        if before.saturating_add(bytes) > self.1 {
            return Err(format!(
                "it unpacks to more than {} MB, too much for a SoundFont",
                self.1 >> 20
            ));
        }
        Ok(())
    }
}

/// One sample's frames, as 16-bit little-endian bytes, counted against the budget
/// with the silence that will follow it.
fn decode(smpl: &[u8], h: &Header, budget: &Budget) -> Result<Vec<u8>, String> {
    budget.spend(GAP * 2)?;
    if h.kind & VORBIS == 0 {
        // Already PCM: start and end are frames.
        let (s, e) = (h.start as usize * 2, h.end as usize * 2);
        let pcm = smpl.get(s..e).ok_or("outside smpl")?;
        budget.spend(pcm.len())?;
        return Ok(pcm.to_vec());
    }
    let ogg = smpl
        .get(h.start as usize..h.end as usize)
        .ok_or("outside smpl")?;
    let mut reader = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(ogg))
        .map_err(|e| e.to_string())?;
    let channels = usize::from(reader.ident_hdr.audio_channels.max(1));
    let serial = reader.stream_serial();
    let mut out = Vec::new();
    while let Some(packet) = reader.read_dec_packet_itl().map_err(|e| e.to_string())? {
        // One stream per sample: a chained stream (another serial, perhaps with
        // another number of channels) is not a SoundFont 3 sample.
        if reader.stream_serial() != serial {
            return Err("more than one Ogg stream".into());
        }
        budget.spend(packet.len().div_ceil(channels) * 2)?;
        // A stereo stream (not written by MuseScore) is kept as its first channel.
        for frame in packet.chunks(channels) {
            out.extend_from_slice(&frame[0].to_le_bytes());
        }
    }
    // The last packet decodes whole; the last page's granule position says where
    // the sound really ends.
    if let Some(end) = reader.get_last_absgp() {
        out.truncate((end as usize).saturating_mul(2).min(out.len()));
    }
    Ok(out)
}

/// The chunks between `from` and `to`: their ids, where their data starts, and its
/// length (cut to what is there).
fn chunks(b: &[u8], from: usize, to: usize) -> impl Iterator<Item = (&[u8], usize, usize)> {
    let to = to.min(b.len());
    let mut at = from;
    std::iter::from_fn(move || {
        if at + 8 > to {
            return None;
        }
        let id = &b[at..at + 4];
        let n = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
        let o = at + 8;
        let n = n.min(to - o);
        at = o + n + (n & 1);
        Some((id, o, n))
    })
}

/// The first chunk with this id anywhere in the file, looking inside lists.
fn find(b: &[u8], id: &[u8; 4]) -> Option<(usize, usize)> {
    if b.len() < 12 {
        return None;
    }
    chunks(b, 12, b.len()).find_map(|(cid, o, n)| {
        if cid == b"LIST" && n >= 4 {
            chunks(b, o + 4, o + n)
                .find(|c| c.0 == id)
                .map(|(_, o, n)| (o, n))
        } else {
            (cid == id).then_some((o, n))
        }
    })
}

fn size(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| "the unpacked SoundFont is over 4 GB".into())
}

fn push_chunk(out: &mut Vec<u8>, id: &[u8], data: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

fn list_header(out: &mut Vec<u8>, name: &[u8; 4], body: usize) -> Result<(), String> {
    out.extend_from_slice(b"LIST");
    out.extend_from_slice(&size(4 + body)?.to_le_bytes());
    out.extend_from_slice(name);
    Ok(())
}

/// Reads byte buffers one after another, freeing each when it has been read.
struct Pieces {
    parts: Vec<Vec<u8>>,
    part: usize,
    at: usize,
}

impl Read for Pieces {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while let Some(p) = self.parts.get_mut(self.part) {
            if self.at < p.len() {
                let n = buf.len().min(p.len() - self.at);
                buf[..n].copy_from_slice(&p[self.at..self.at + n]);
                self.at += n;
                return Ok(n);
            }
            *p = Vec::new();
            self.part += 1;
            self.at = 0;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_sf3_that_would_unpack_to_too_much_is_refused() {
        // The one sample's header repeated, every copy pointing at the same stream,
        // so the file stays small and what it unpacks to grows with the copies.
        let packed =
            std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sine.sf3")).unwrap();
        let shdr = packed.windows(4).rposition(|w| w == b"shdr").unwrap();
        let (sample, eos) = (shdr + 8, shdr + 8 + SHDR);
        let bomb = |copies: usize| {
            let mut body = Vec::new();
            for _ in 0..copies {
                body.extend_from_slice(&packed[sample..sample + SHDR]);
            }
            body.extend_from_slice(&packed[eos..eos + SHDR]);
            let mut out = packed[..shdr].to_vec();
            push_chunk(&mut out, b"shdr", &body);
            // The sizes of the pdta list and of the whole file grow with it.
            let grow = (out.len() - packed.len()) as u32;
            let pdta = out.windows(4).position(|w| w == b"pdta").unwrap() - 4;
            for at in [4, pdta] {
                let n = u32::from_le_bytes(out[at..at + 4].try_into().unwrap()) + grow;
                out[at..at + 4].copy_from_slice(&n.to_le_bytes());
            }
            out
        };
        // The sine is 128 frames: 256 bytes, and 92 of silence after it.
        assert!(unpack_within(&bomb(10), 10 * 348).is_ok());
        let e = unpack_within(&bomb(11), 10 * 348).err().expect("refused");
        assert!(e.contains("too much for a SoundFont"), "{e}");
    }
}
