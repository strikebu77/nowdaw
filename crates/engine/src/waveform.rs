//! A stereo min/max pyramid shared by recorded media and growing takes.
//! Level 0 summarizes 128 frames, higher levels combine eight children.
//! Partial blocks stay in the PCM, so queries remain exact at any zoom.
use crate::{Channels, Frame};

const BASE: usize = 128;
const SHIFT: u32 = 3;
const GROUP: usize = 1 << SHIFT;

#[derive(Debug, Default, Clone, Copy)]
struct Range {
    min: Frame,
    max: Frame,
}
impl Range {
    #[inline]
    fn push(&mut self, frame: Frame) {
        for (i, s) in frame.into_iter().enumerate() {
            self.min[i] = self.min[i].min(s);
            self.max[i] = self.max[i].max(s);
        }
    }
    #[inline]
    fn join(&mut self, other: Self) {
        for i in 0..2 {
            self.min[i] = self.min[i].min(other.min[i]);
            self.max[i] = self.max[i].max(other.max[i]);
        }
    }
    fn channels(self, channels: Channels) -> [f32; 2] {
        let lo = channels.map(self.min);
        let hi = channels.map(self.max);
        [lo[0].min(lo[1]), hi[0].max(hi[1])]
    }
}

#[derive(Debug, Default)]
pub struct Waveform {
    levels: Vec<Vec<Range>>,
}
impl Waveform {
    /// Pass the entire append-only buffer. Only complete new blocks are read.
    pub fn extend(&mut self, frames: &[Frame]) {
        let count = frames.len() / BASE;
        if count == 0 {
            return;
        }
        if self.levels.is_empty() {
            self.levels.push(Vec::with_capacity(count));
        }
        let level = &mut self.levels[0];
        if level.len() >= count {
            return;
        }
        let start = level.len() * BASE;
        level.reserve(count - level.len());
        for block in frames[start..].chunks_exact(BASE) {
            let mut range = Range::default();
            for frame in block {
                range.push(*frame);
            }
            level.push(range);
        }
        let mut i = 1;
        loop {
            let blocks = self.levels[i - 1].len() / GROUP;
            if blocks == 0 {
                break;
            }
            if self.levels.len() == i {
                self.levels.push(Vec::with_capacity(blocks));
            }
            let (prior, next) = self.levels.split_at_mut(i);
            let dst = &mut next[0];
            if blocks == dst.len() {
                break;
            }
            for group in prior[i - 1][dst.len() * GROUP..].chunks_exact(GROUP) {
                let mut range = Range::default();
                for &chunk in group {
                    range.join(chunk);
                }
                dst.push(range);
            }
            i += 1;
        }
    }
    /// Exact inclusive amplitude range for the half-open interval [from,to).
    pub fn peak(&self, frames: &[Frame], from: usize, to: usize, channels: Channels) -> [f32; 2] {
        let mut range = Range::default();
        let end = to.min(frames.len());
        let mut start = from.min(end);
        let cached = self.levels.first().map_or(0, |v| v.len() * BASE).min(end);
        let aligned = start.next_multiple_of(BASE).min(end);
        for &s in &frames[start..aligned] {
            range.push(s);
        }
        start = aligned;
        while start + BASE <= cached {
            let index = start / BASE;
            let blocks = (cached - start) / BASE;
            // Each level consumes three bits of the block index. Choose
            // the largest aligned, fully contained block in constant time.
            let level = index.trailing_zeros().min(blocks.ilog2()) / SHIFT;
            let shift = level * SHIFT;
            range.join(self.levels[level as usize][index >> shift]);
            start += BASE << shift;
        }
        for &s in &frames[start..end] {
            range.push(s);
        }
        range.channels(channels)
    }
}
