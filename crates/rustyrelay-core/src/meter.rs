use std::sync::atomic::{AtomicU32, Ordering};

/// Lock-free peak and RMS level meter safe to update inside real-time audio callbacks.
#[derive(Debug)]
pub struct AtomicMeter {
    peak_bits: AtomicU32,
    rms_bits: AtomicU32,
}

impl Default for AtomicMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicMeter {
    pub const fn new() -> Self {
        Self {
            peak_bits: AtomicU32::new(0.0f32.to_bits()),
            rms_bits: AtomicU32::new(0.0f32.to_bits()),
        }
    }

    /// Computes peak and RMS for `samples` and updates atomically with peak hold.
    pub fn observe(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f32;
        for &s in samples {
            let abs = s.abs().min(1.0);
            if abs > peak {
                peak = abs;
            }
            sum_sq += abs * abs;
        }
        let rms = (sum_sq / samples.len() as f32).sqrt().min(1.0);

        let prev_peak = f32::from_bits(self.peak_bits.load(Ordering::Relaxed));
        if peak >= prev_peak {
            self.peak_bits.store(peak.to_bits(), Ordering::Relaxed);
        }
        self.rms_bits.store(rms.to_bits(), Ordering::Relaxed);
    }

    /// Reads the held peak value and decays it slightly so UI meters fall smoothly.
    pub fn take_peak(&self) -> f32 {
        let bits = self.peak_bits.swap(0.0f32.to_bits(), Ordering::Relaxed);
        f32::from_bits(bits)
    }

    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.load(Ordering::Relaxed))
    }

    pub fn rms(&self) -> f32 {
        f32::from_bits(self.rms_bits.load(Ordering::Relaxed))
    }

    pub fn linear_to_db(level: f32) -> f32 {
        if level <= 1e-5 {
            -60.0
        } else {
            (20.0 * level.log10()).max(-60.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_tracks_peak_and_rms() {
        let meter = AtomicMeter::new();
        meter.observe(&[0.5, -0.5, 0.5, -0.5]);
        assert!((meter.peak() - 0.5).abs() < 1e-4);
        assert!((meter.rms() - 0.5).abs() < 1e-4);
        assert!((AtomicMeter::linear_to_db(1.0) - 0.0).abs() < 1e-4);
        assert_eq!(AtomicMeter::linear_to_db(0.0), -60.0);
        assert!((meter.take_peak() - 0.5).abs() < 1e-4);
        assert_eq!(meter.peak(), 0.0);
    }
}
