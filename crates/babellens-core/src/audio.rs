/// Target sample rate expected by Qwen3-ASR, Whisper, and Silero VAD.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Downmix interleaved multi-channel PCM f32 audio into mono.
pub fn downmix_to_mono(samples: &[f32], channels: u16) -> Vec<f32> {
    let ch = channels.max(1) as usize;
    if ch == 1 {
        return samples.to_vec();
    }
    let frames = samples.len() / ch;
    let mut mono = Vec::with_capacity(frames);
    for frame in samples.chunks_exact(ch) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / ch as f32);
    }
    mono
}

/// Linearly resample mono f32 audio from `src_rate` to `dst_rate`.
pub fn resample_linear(mono: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if mono.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return mono.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((mono.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = mono[idx.min(mono.len() - 1)];
        let s1 = mono[(idx + 1).min(mono.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

/// Compute root-mean-square energy of a PCM chunk.
pub fn rms_energy(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Encode mono f32 PCM samples (`[-1.0, 1.0]`) into a standard 16-bit RIFF WAV buffer.
pub fn encode_wav_i16(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);

    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    // fmt chunk
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample

    // data chunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let v = (clamped * i16::MAX as f32) as i16;
        buf.extend_from_slice(&v.to_le_bytes());
    }
    buf
}

/// Energy-gated utterance segmenter with a 150 ms pre-roll ring buffer so the first syllable
/// of speech is never clipped when voice activity begins.
#[derive(Debug)]
pub struct EnergySegmenter {
    sample_rate: u32,
    rms_threshold: f32,
    silence_ms_to_flush: u64,
    max_chunk_ms: u64,
    preroll_max_samples: usize,
    preroll: Vec<f32>,
    buffer: Vec<f32>,
    speech_active: bool,
    silent_samples: usize,
}

impl EnergySegmenter {
    pub fn new(sample_rate: u32, rms_threshold: f32, silence_ms_to_flush: u64, max_chunk_ms: u64) -> Self {
        let preroll_max_samples = (sample_rate as usize * 150) / 1000;
        Self {
            sample_rate,
            rms_threshold,
            silence_ms_to_flush,
            max_chunk_ms,
            preroll_max_samples,
            preroll: Vec::with_capacity(preroll_max_samples),
            buffer: Vec::new(),
            speech_active: false,
            silent_samples: 0,
        }
    }

    /// Push incoming mono samples; returns a completed utterance buffer if a boundary was reached.
    pub fn push(&mut self, samples: &[f32]) -> Option<Vec<f32>> {
        if samples.is_empty() {
            return None;
        }
        let energy = rms_energy(samples);
        let silence_limit = (self.sample_rate as u64 * self.silence_ms_to_flush / 1000) as usize;
        let max_samples = (self.sample_rate as u64 * self.max_chunk_ms / 1000) as usize;

        if energy >= self.rms_threshold {
            if !self.speech_active && !self.preroll.is_empty() {
                self.buffer.extend_from_slice(&self.preroll);
                self.preroll.clear();
            }
            self.speech_active = true;
            self.silent_samples = 0;
            self.buffer.extend_from_slice(samples);
        } else if self.speech_active {
            self.buffer.extend_from_slice(samples);
            self.silent_samples += samples.len();
            if self.silent_samples >= silence_limit {
                self.speech_active = false;
                self.silent_samples = 0;
                let out = std::mem::take(&mut self.buffer);
                return Some(out);
            }
        } else {
            // Keep rolling 150 ms pre-roll while idle
            self.preroll.extend_from_slice(samples);
            if self.preroll.len() > self.preroll_max_samples {
                let excess = self.preroll.len() - self.preroll_max_samples;
                self.preroll.drain(0..excess);
            }
        }

        if self.speech_active && self.buffer.len() >= max_samples {
            self.silent_samples = 0;
            let out = std::mem::take(&mut self.buffer);
            return Some(out);
        }

        None
    }

    /// Flush any remaining buffered speech.
    pub fn flush(&mut self) -> Option<Vec<f32>> {
        self.speech_active = false;
        self.silent_samples = 0;
        self.preroll.clear();
        if self.buffer.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.buffer))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_encoding_has_valid_header() {
        let samples = vec![0.0f32, 0.5, -0.5, 1.0];
        let wav = encode_wav_i16(&samples, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + samples.len() * 2);
    }

    #[test]
    fn downmix_and_resample_work() {
        let stereo = vec![1.0, -1.0, 0.5, 0.5];
        let mono = downmix_to_mono(&stereo, 2);
        assert_eq!(mono, vec![0.0, 0.5]);

        let forty_eight = vec![0.25f32; 4800];
        let sixteen = resample_linear(&forty_eight, 48_000, 16_000);
        assert_eq!(sixteen.len(), 1600);
    }

    #[test]
    fn segmenter_emits_after_silence() {
        let mut seg = EnergySegmenter::new(16_000, 0.02, 300, 5000);
        let loud = vec![0.2f32; 1600]; // 100ms
        let quiet = vec![0.0f32; 1600]; // 100ms
        assert!(seg.push(&quiet).is_none());
        assert!(seg.push(&loud).is_none());
        assert!(seg.push(&quiet).is_none());
        assert!(seg.push(&quiet).is_none());
        let chunk = seg.push(&quiet).expect("should emit after 300ms silence");
        // Includes 100ms pre-roll + 100ms loud + 300ms trailing silence = 500ms
        assert_eq!(chunk.len(), 1600 * 5);
    }
}
