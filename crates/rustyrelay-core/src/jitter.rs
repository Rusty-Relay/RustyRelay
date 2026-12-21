use std::collections::BTreeMap;

use rustyrelay_proto::LatencyPreset;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JitterStats {
    pub received: u64,
    pub lost: u64,
    pub late_dropped: u64,
    pub underruns: u64,
    pub buffered_packets: usize,
    pub target_packets: usize,
}

impl JitterStats {
    pub fn loss_percent(&self) -> f32 {
        let total = self.received + self.lost;
        if total == 0 {
            0.0
        } else {
            (self.lost as f32 / total as f32) * 100.0
        }
    }
}

/// Sequence-ordered jitter buffer that absorbs UDP reordering and packet loss.
pub struct JitterBuffer {
    target_packets: usize,
    max_packets: usize,
    queue: BTreeMap<u32, Vec<u8>>,
    next_seq: Option<u32>,
    primed: bool,
    stats: JitterStats,
}

impl JitterBuffer {
    pub fn new(preset: LatencyPreset, frame_duration_ms: f32) -> Self {
        let ms = frame_duration_ms.max(1.0);
        let target_packets = ((preset.target_buffer_ms() as f32) / ms).ceil().max(1.0) as usize;
        let max_packets = target_packets.saturating_mul(6).max(16);
        Self {
            target_packets,
            max_packets,
            queue: BTreeMap::new(),
            next_seq: None,
            primed: false,
            stats: JitterStats {
                target_packets,
                ..JitterStats::default()
            },
        }
    }

    pub fn push(&mut self, seq: u32, payload: Vec<u8>) {
        self.stats.received += 1;

        if let Some(expected) = self.next_seq {
            if seq < expected {
                if self.primed {
                    self.stats.late_dropped += 1;
                    return;
                }
                self.next_seq = Some(seq);
            }
        }

        // Guard against unbounded memory growth if playback stalls.
        if self.queue.len() >= self.max_packets {
            if let Some(oldest) = self.queue.keys().next().copied() {
                self.queue.remove(&oldest);
                if self.next_seq.is_none_or(|n| oldest >= n) {
                    self.next_seq = Some(oldest.saturating_add(1));
                }
                self.stats.late_dropped += 1;
            }
        }

        self.queue.insert(seq, payload);
        if self.next_seq.is_none() {
            self.next_seq = Some(seq);
        }
        if self.queue.len() >= self.target_packets {
            self.primed = true;
        }
        self.stats.buffered_packets = self.queue.len();
    }

    /// Returns the next in-order payload, or `None` if buffering or packet lost.
    pub fn pop(&mut self) -> Option<Vec<u8>> {
        if !self.primed {
            self.stats.buffered_packets = self.queue.len();
            return None;
        }

        let expected = self.next_seq?;
        if let Some(payload) = self.queue.remove(&expected) {
            self.next_seq = Some(expected.saturating_add(1));
            self.stats.buffered_packets = self.queue.len();
            return Some(payload);
        }

        // If future packets already waited past target depth, declare loss and skip ahead.
        if self.queue.len() >= self.target_packets {
            if let Some(&first_avail) = self.queue.keys().next() {
                if first_avail > expected {
                    self.stats.lost += u64::from(first_avail - expected);
                    self.next_seq = Some(first_avail.saturating_add(1));
                    let payload = self.queue.remove(&first_avail);
                    self.stats.buffered_packets = self.queue.len();
                    return payload;
                }
            }
        }

        self.stats.underruns += 1;
        if self.queue.is_empty() {
            self.primed = false;
        }
        self.stats.buffered_packets = self.queue.len();
        None
    }

    pub fn stats(&self) -> JitterStats {
        let mut s = self.stats;
        s.buffered_packets = self.queue.len();
        s
    }

    pub fn reset(&mut self) {
        self.queue.clear();
        self.next_seq = None;
        self.primed = false;
        self.stats = JitterStats {
            target_packets: self.target_packets,
            ..JitterStats::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorders_out_of_order_packets() {
        let mut jb = JitterBuffer::new(LatencyPreset::Balanced, 10.0);
        // target = ceil(25/10) = 3 packets
        jb.push(2, vec![2]);
        jb.push(0, vec![0]);
        assert!(jb.pop().is_none()); // not primed yet
        jb.push(1, vec![1]);

        assert_eq!(jb.pop(), Some(vec![0]));
        assert_eq!(jb.pop(), Some(vec![1]));
        assert_eq!(jb.pop(), Some(vec![2]));
        assert_eq!(jb.stats().lost, 0);
        assert_eq!(jb.stats().late_dropped, 0);
    }

    #[test]
    fn counts_lost_and_late_packets() {
        let mut jb = JitterBuffer::new(LatencyPreset::UltraLow, 10.0);
        // target = 1 packet
        jb.push(10, vec![10]);
        assert_eq!(jb.pop(), Some(vec![10]));

        // Packet 9 arrives after 10 was played.
        jb.push(9, vec![9]);
        assert_eq!(jb.stats().late_dropped, 1);

        // Packet 11 missing; 12 arrives and triggers loss skip.
        jb.push(12, vec![12]);
        assert_eq!(jb.pop(), Some(vec![12]));
        assert_eq!(jb.stats().lost, 1);
    }
}
