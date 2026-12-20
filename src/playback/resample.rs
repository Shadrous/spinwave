//! Converts interleaved samples between rates by linear interpolation, a
//! batch at a time.

/// Keeps what it needs between batches, so they join seamlessly.
pub(super) struct LinearResampler {
    /// Input frames advanced per output frame.
    step: f64,
    channels: usize,
    /// Interleaved input not yet fully consumed.
    input: Vec<f32>,
    /// Position of the next output frame, in input frames from `input[0]`.
    pos: f64,
}

impl LinearResampler {
    pub(super) fn new(from_rate: u32, to_rate: u32, channels: usize) -> Self {
        Self {
            step: f64::from(from_rate) / f64::from(to_rate.max(1)),
            channels: channels.max(1),
            input: Vec::new(),
            pos: 0.0,
        }
    }

    pub(super) fn extend(&mut self, samples: impl IntoIterator<Item = f32>) {
        self.input.extend(samples);
    }

    /// Convert what the buffered input allows into `out`. Keeps the last
    /// frame for interpolating across batches, unless `last` is set.
    pub(super) fn convert_into(&mut self, out: &mut Vec<f32>, last: bool) {
        let ch = self.channels;
        let frames = self.input.len() / ch;
        if (self.step - 1.0).abs() < f64::EPSILON {
            out.extend_from_slice(&self.input[..frames * ch]);
            self.input.drain(..frames * ch);
            return;
        }
        loop {
            let i = self.pos as usize;
            if i + 1 >= frames {
                if last && i < frames {
                    out.extend_from_slice(&self.input[i * ch..(i + 1) * ch]);
                    self.pos += self.step;
                    continue;
                }
                break;
            }
            let f = (self.pos - i as f64) as f32;
            let (a, b) = (&self.input[i * ch..(i + 1) * ch], &self.input[(i + 1) * ch..(i + 2) * ch]);
            out.extend(a.iter().zip(b).map(|(a, b)| a + (b - a) * f));
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(frames);
        self.input.drain(..used * ch);
        self.pos -= used as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| [i as f32, -(i as f32)]).collect()
    }

    #[test]
    fn resampler_matches_rate_ratio_and_interpolates_linearly() {
        let mut r = LinearResampler::new(44_100, 48_000, 2);
        r.extend(ramp(44_100));
        let mut out = Vec::new();
        r.convert_into(&mut out, true);
        // One second in, one second out (± a frame).
        assert!((out.len() as i64 / 2 - 48_000).abs() <= 1, "{}", out.len());
        // A ramp stays a ramp: frame k sits at k * 44100/48000.
        for k in [0usize, 1, 1000, 47_000] {
            let want = k as f32 * 44_100.0 / 48_000.0;
            assert!((out[k * 2] - want).abs() < 1e-2, "frame {k}: {} vs {want}", out[k * 2]);
            assert!((out[k * 2 + 1] + want).abs() < 1e-2);
        }
    }

    #[test]
    fn resampler_batches_join_seamlessly() {
        let input = ramp(10_000);
        let mut whole = LinearResampler::new(44_100, 48_000, 2);
        whole.extend(input.iter().copied());
        let mut a = Vec::new();
        whole.convert_into(&mut a, true);

        let mut parts = LinearResampler::new(44_100, 48_000, 2);
        let mut b = Vec::new();
        for (n, chunk) in input.chunks(2 * 777).enumerate() {
            parts.extend(chunk.iter().copied());
            parts.convert_into(&mut b, (n + 1) * 2 * 777 >= input.len());
        }
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-3));
    }

    #[test]
    fn resampler_passes_equal_rates_through() {
        let mut r = LinearResampler::new(48_000, 48_000, 2);
        r.extend(ramp(100));
        let mut out = Vec::new();
        r.convert_into(&mut out, true);
        assert_eq!(out, ramp(100));
    }
}
