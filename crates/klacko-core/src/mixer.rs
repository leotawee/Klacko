//! Polyphonic voice mixer. The audio thread calls `render_*`; key handlers call `play`.
//!
//! Voices index into the `Pack` passed to `render_*`, so that pack must not be replaced
//! while any voice is active (see `packs::Pack`).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::packs::Pack;

pub const VOICES: usize = 32;
const RESERVED: u32 = u32::MAX;

pub struct Mixer {
    /// Sound index + 1 for an active voice, 0 when free, `RESERVED` while `play` is claiming it.
    slots: [AtomicU32; VOICES],
    /// Playback position in source frames, as f64 bits.
    pos: [AtomicU64; VOICES],
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            slots: [const { AtomicU32::new(0) }; VOICES],
            pos: [const { AtomicU64::new(0) }; VOICES],
        }
    }

    /// Starts `sound` on a free voice. Returns false when all voices are busy.
    ///
    /// A voice is claimed as `RESERVED` before its position is reset and its tag published, so
    /// `mix` never sees a tag paired with another play's stale position.
    pub fn play(&self, sound: usize) -> bool {
        let tag = u32::try_from(sound + 1).expect("sound index fits in u32");
        for (slot, pos) in self.slots.iter().zip(&self.pos) {
            if slot.load(Ordering::Relaxed) == 0
                && slot
                    .compare_exchange(0, RESERVED, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
            {
                pos.store(0f64.to_bits(), Ordering::Relaxed);
                slot.store(tag, Ordering::Release);
                return true;
            }
        }
        false
    }

    pub fn active(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.load(Ordering::Acquire) != 0)
            .count()
    }

    /// Writes interleaved stereo in [-1, 1]. `out.len()` must be even.
    pub fn render_f32(&self, pack: &Pack, gain: f32, out_rate: u32, out: &mut [f32]) {
        out.fill(0.0);
        self.mix(pack, out_rate, out.len() / 2, |f, l, r| {
            out[2 * f] += l * gain;
            out[2 * f + 1] += r * gain;
        });
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }

    /// Writes interleaved stereo 16-bit. Each voice is truncated to i32 before summing, the sum
    /// saturates instead of wrapping, and the result is clamped. `out.len()` must be even.
    pub fn render_i16(&self, pack: &Pack, gain: f32, out_rate: u32, out: &mut [i16]) {
        const CHUNK: usize = 256;
        let gain = f64::from(gain) * 32767.0;
        let mut acc = [0i32; CHUNK * 2];
        for chunk in out.chunks_mut(CHUNK * 2) {
            let n = chunk.len();
            acc[..n].fill(0);
            self.mix(pack, out_rate, n / 2, |f, l, r| {
                // Saturate instead of wrapping: enough loud voices must stay loud, not flip sign.
                acc[2 * f] = acc[2 * f].saturating_add((f64::from(l) * gain) as i32);
                acc[2 * f + 1] = acc[2 * f + 1].saturating_add((f64::from(r) * gain) as i32);
            });
            for (o, a) in chunk.iter_mut().zip(&acc[..n]) {
                *o = (*a).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            }
        }
    }

    /// Advances every active voice by `frames` output frames, calling `add(frame, left, right)`
    /// with each voice's raw sample. Voices that reach the end of their sound are freed.
    fn mix(&self, pack: &Pack, out_rate: u32, frames: usize, mut add: impl FnMut(usize, f32, f32)) {
        for (slot, pos_cell) in self.slots.iter().zip(&self.pos) {
            let tag = slot.load(Ordering::Acquire);
            if tag == 0 || tag == RESERVED {
                continue;
            }
            let Some(sound) = pack.sounds.get(tag as usize - 1) else {
                slot.store(0, Ordering::Release);
                continue;
            };
            let step = f64::from(sound.rate) / f64::from(out_rate);
            let len = sound.frames() as f64;
            let mut pos = f64::from_bits(pos_cell.load(Ordering::Relaxed));
            for f in 0..frames {
                if pos >= len {
                    break;
                }
                let i = pos as usize * 2;
                add(f, sound.samples[i], sound.samples[i + 1]);
                pos += step;
            }
            // Publish the position before freeing: a `play` that claims the slot afterwards
            // resets it, and must not be overwritten by this stale value.
            pos_cell.store(pos.to_bits(), Ordering::Relaxed);
            if pos >= len {
                slot.store(0, Ordering::Release);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::Pcm;

    fn pack_of(rate: u32, frames: usize, value: f32) -> Pack {
        Pack {
            sounds: vec![Pcm {
                samples: vec![value; frames * 2],
                rate,
            }],
            generic: vec![0],
            special: [None; 16],
        }
    }

    fn voice_frames(mixer: &Mixer, pack: &Pack, out_rate: u32) -> usize {
        let mut n = 0;
        mixer.mix(pack, out_rate, 1000, |_, _, _| n += 1);
        n
    }

    #[test]
    fn sound_length_follows_rate_ratio() {
        let m = Mixer::new();
        let pack = pack_of(22050, 100, 0.5);
        assert!(m.play(0));
        assert_eq!(voice_frames(&m, &pack, 44100), 200);
        assert_eq!(m.active(), 0, "voice frees itself when the sound ends");

        let pack = pack_of(44100, 100, 0.5);
        assert!(m.play(0));
        assert_eq!(voice_frames(&m, &pack, 44100), 100);
    }

    #[test]
    fn full_scale_sums_clamp_to_i16_range() {
        let m = Mixer::new();
        let loud = pack_of(44100, 4, 1.0);
        let mut out = [0i16; 8];
        for _ in 0..VOICES {
            assert!(m.play(0));
        }
        assert!(!m.play(0), "33rd voice is refused");
        m.render_i16(&loud, 1.0, 44100, &mut out);
        assert!(out.iter().all(|&s| s == i16::MAX));

        let quiet = pack_of(44100, 4, -1.0);
        for _ in 0..VOICES {
            assert!(m.play(0));
        }
        m.render_i16(&quiet, 1.0, 44100, &mut out);
        assert!(out.iter().all(|&s| s == i16::MIN));
    }

    #[test]
    fn loud_voices_saturate_instead_of_wrapping() {
        let m = Mixer::new();
        // Two voices at 1e5 with gain 1.0 overflow i32 when summed; without saturating_add
        // the wrapped sum (-2) would render as near-silence.
        let loud = pack_of(44100, 1, 1e5);
        assert!(m.play(0));
        assert!(m.play(0));
        let mut out = [0i16; 2];
        m.render_i16(&loud, 1.0, 44100, &mut out);
        assert_eq!(out, [i16::MAX; 2]);
    }

    #[test]
    fn f32_output_is_clamped() {
        let m = Mixer::new();
        let loud = pack_of(44100, 4, 1.0);
        for _ in 0..4 {
            assert!(m.play(0));
        }
        let mut out = [0f32; 8];
        m.render_f32(&loud, 1.0, 44100, &mut out);
        assert!(out.iter().all(|&s| s == 1.0));
    }

    #[test]
    fn concurrent_play_and_mix_never_lose_a_sound() {
        const PLAYS: usize = 200_000;
        let m = Mixer::new();
        let pack = pack_of(44100, 1, 1.0);
        let plays = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicBool::new(false);
        let mut rendered = 0usize;
        std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..PLAYS {
                    if m.play(0) {
                        plays.fetch_add(1, Ordering::Relaxed);
                    }
                }
                done.store(true, Ordering::Release);
            });
            while !(done.load(Ordering::Acquire) && m.active() == 0) {
                m.mix(&pack, 44100, 1, |_, _, _| rendered += 1);
            }
        });
        assert_eq!(rendered, plays.load(Ordering::Relaxed));
    }
}
