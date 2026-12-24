//! Sound files. TPF3 plays `.wav` files that are mono, 16 bit and 48,000 Hz
//! (stereo ones confuse its distance and direction). Anything else that's picked
//! (another `.wav`, MP3, OGG, FLAC, AIFF) is turned into that.

use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// The sample rate the game wants.
pub const RATE: u32 = 48_000;

/// File endings [`read`] understands, for file pickers.
pub const READABLE: &[&str] = &["wav", "mp3", "ogg", "flac", "aif", "aiff"];

/// What a `.wav` file says about itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavInfo {
    pub channels: u16,
    pub rate: u32,
    pub bits: u16,
    /// Plain PCM samples, not floats or a compressed kind.
    pub pcm: bool,
    pub seconds: f32,
}

impl WavInfo {
    /// Read the header of a `.wav`.
    pub fn read(b: &[u8]) -> Option<WavInfo> {
        if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
            return None;
        }
        let u16_at = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
        let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
        let mut at = 12;
        let mut info = None;
        while let (Some(id), Some(len)) = (b.get(at..at + 4), u32_at(at + 4)) {
            let body = at + 8;
            if id == b"fmt " {
                let mut tag = u16_at(body)?;
                // The extensible kind keeps the real one further on.
                if tag == 0xFFFE && len >= 26 {
                    tag = u16_at(body + 24)?;
                }
                info = Some((
                    WavInfo {
                        channels: u16_at(body + 2)?,
                        rate: u32_at(body + 4)?,
                        bits: u16_at(body + 14)?,
                        pcm: tag == 1,
                        seconds: 0.0,
                    },
                    u32_at(body + 8)?,
                ));
            } else if id == b"data" {
                let (mut i, bytes_per_second) = info?;
                let have = (b.len() - body).min(len as usize);
                i.seconds = have as f32 / bytes_per_second.max(1) as f32;
                return Some(i);
            }
            at = body.checked_add(len as usize + (len as usize & 1))?;
        }
        None
    }

    /// What about it the game doesn't want, in plain words.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.channels != 1 {
            out.push(match self.channels {
                2 => "is stereo; the game needs mono".to_string(),
                n => format!("has {n} channels; the game needs mono"),
            });
        }
        if !self.pcm {
            out.push("isn't plain 16-bit PCM".into());
        } else if self.bits != 16 {
            out.push(format!("is {} bit; the game needs 16 bit", self.bits));
        }
        if self.rate != RATE {
            out.push(format!("is {} Hz; the game needs {RATE} Hz", self.rate));
        }
        out
    }
}

/// Sound as numbers from -1 to 1, one channel.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clip {
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Clip {
    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.rate.max(1) as f32
    }

    /// The same sound at another sample rate.
    pub fn at_rate(&self, rate: u32) -> Clip {
        if rate == self.rate || self.rate == 0 || rate == 0 {
            return self.clone();
        }
        let step = self.rate as f64 / rate as f64;
        // Going down, everything the new rate can't hold has to go first.
        let cut = (1.0 / step).min(1.0) * 0.96;
        let half = (24.0 / cut).ceil() as i64;
        let count = (self.samples.len() as f64 / step).round() as usize;
        let samples = (0..count)
            .map(|i| {
                let x = i as f64 * step;
                let mid = x.floor() as i64;
                let (mut sum, mut weight) = (0.0, 0.0);
                for j in mid - half + 1..=mid + half {
                    let d = x - j as f64;
                    let window = 0.5 + 0.5 * (std::f64::consts::PI * d / (half as f64 + 1.0)).cos();
                    let a = std::f64::consts::PI * d * cut;
                    let w = window * if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                    weight += w;
                    if let Some(s) = usize::try_from(j).ok().and_then(|j| self.samples.get(j)) {
                        sum += w * *s as f64;
                    }
                }
                (sum / weight) as f32
            })
            .collect();
        Clip { rate, samples }
    }

    /// A mono 16-bit `.wav` at this clip's rate.
    pub fn to_wav(&self) -> Vec<u8> {
        let len = (self.samples.len() * 2) as u32;
        let mut b = Vec::with_capacity(44 + len as usize);
        b.extend(b"RIFF");
        b.extend((36 + len).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(self.rate.to_le_bytes());
        b.extend((self.rate * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(len.to_le_bytes());
        for s in &self.samples {
            b.extend(((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        b
    }
}

/// Decode a sound file to mono. `ending` (`mp3`) helps to tell what it is.
pub fn read(bytes: Vec<u8>, ending: &str) -> Result<Clip, String> {
    let stream = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ending);
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|_| {
            "it isn't a sound file the editor can read (WAV, MP3, OGG Vorbis, FLAC or AIFF)"
        })?
        .format;
    let track = format.default_track().ok_or("there's no sound in it")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| "its kind of compression isn't supported")?;
    let mut clip = Clip::default();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("it's damaged: {e}")),
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(a) => a,
            // One bad packet is a click at worst.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("it's damaged: {e}")),
        };
        let spec = *audio.spec();
        clip.rate = spec.rate;
        let n = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
        buf.copy_interleaved_ref(audio);
        clip.samples.extend(
            buf.samples()
                .chunks_exact(n)
                .map(|c| c.iter().sum::<f32>() / n as f32),
        );
    }
    if clip.samples.is_empty() {
        return Err("there's no sound in it".into());
    }
    Ok(clip)
}

/// The file at `path` as the game wants it, and whether it had to be converted. A
/// `.wav` that is already right is kept to the byte.
pub fn for_game(path: &Path) -> Result<(Vec<u8>, bool), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if WavInfo::read(&bytes).is_some_and(|i| i.problems().is_empty()) {
        return Ok((bytes, false));
    }
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    let clip = read(bytes, &ending.to_ascii_lowercase())?;
    Ok((clip.at_rate(RATE).to_wav(), true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, seconds: f32) -> Clip {
        let n = (rate as f32 * seconds) as usize;
        Clip {
            rate,
            samples: (0..n)
                .map(|i| 0.5 * (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin())
                .collect(),
        }
    }

    /// How strong `hz` is in the middle of a clip.
    fn level(c: &Clip, hz: f32) -> f32 {
        let s = &c.samples[c.samples.len() / 4..c.samples.len() * 3 / 4];
        let (mut a, mut b) = (0.0, 0.0);
        for (i, v) in s.iter().enumerate() {
            let x = i as f32 / c.rate as f32 * hz * std::f32::consts::TAU;
            a += v * x.sin();
            b += v * x.cos();
        }
        (a * a + b * b).sqrt() * 2.0 / s.len() as f32
    }

    #[test]
    fn header_and_round_trip() {
        let c = tone(RATE, 440.0, 0.5);
        let wav = c.to_wav();
        let i = WavInfo::read(&wav).unwrap();
        assert_eq!((i.channels, i.rate, i.bits, i.pcm), (1, RATE, 16, true));
        assert!((i.seconds - 0.5).abs() < 1e-3);
        assert!(i.problems().is_empty());
        let back = read(wav, "wav").unwrap();
        assert_eq!(back.samples.len(), c.samples.len());
        assert!(back
            .samples
            .iter()
            .zip(&c.samples)
            .all(|(a, b)| (a - b).abs() < 1e-3));
        assert!(WavInfo::read(b"RIFF").is_none());
    }

    #[test]
    fn stereo_at_another_rate_is_converted() {
        let c = tone(44_100, 1000.0, 1.0);
        // The same sound on both sides, as a stereo file.
        let mut wav = c.to_wav();
        let mono = wav.split_off(44);
        wav.extend(mono.chunks(2).flat_map(|s| [s[0], s[1], s[0], s[1]]));
        let len = (wav.len() - 44) as u32;
        wav[4..8].copy_from_slice(&(len + 36).to_le_bytes());
        wav[22] = 2;
        wav[28..32].copy_from_slice(&(44_100u32 * 4).to_le_bytes());
        wav[32] = 4;
        wav[40..44].copy_from_slice(&len.to_le_bytes());
        let i = WavInfo::read(&wav).unwrap();
        assert_eq!(i.problems().len(), 2, "{:?}", i.problems());

        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.wav");
        std::fs::write(&f, &wav).unwrap();
        let (out, converted) = for_game(&f).unwrap();
        assert!(converted);
        let i = WavInfo::read(&out).unwrap();
        assert!(i.problems().is_empty());
        assert!((i.seconds - 1.0).abs() < 1e-3, "{}", i.seconds);
        let out = read(out, "wav").unwrap();
        assert!((level(&out, 1000.0) - 0.5).abs() < 0.01);

        std::fs::write(&f, c.at_rate(RATE).to_wav()).unwrap();
        assert!(!for_game(&f).unwrap().1);
        std::fs::write(&f, "no sound").unwrap();
        assert!(for_game(&f).is_err());
    }

    #[test]
    fn what_the_lower_rate_cannot_hold_is_removed() {
        let c = tone(96_000, 30_000.0, 0.2).at_rate(RATE);
        // Would fold down to 18,000 Hz without the filter.
        assert!(level(&c, 18_000.0) < 0.005, "{}", level(&c, 18_000.0));
    }
}
