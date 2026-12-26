//! Offline, stereo-linked time and pitch editing. A windowed-sinc resampler
//! establishes pitch. Waveform similarity overlap-add restores the requested
//! duration. Nothing here runs on the hardware thread.
use super::*;
use std::f64::consts::PI;

const TAPS: usize = 32;
const PHASES: usize = 512;
fn kernels(step: f64) -> Vec<[f32; TAPS]> {
    let cutoff = (1. / step.abs()).min(1.);
    (0..=PHASES)
        .map(|i| {
            let phase = i as f64 / PHASES as f64;
            let mut kernel: [f64; TAPS] = std::array::from_fn(|k| {
                let x = k as f64 - ((TAPS / 2) - 1) as f64 - phase;
                let y = x * cutoff * PI;
                let sinc = if y.abs() < 1e-10 { 1. } else { y.sin() / y };
                let t = PI * x / (TAPS as f64 * 0.5);
                sinc * (0.42 + 0.5 * t.cos() + 0.08 * (2. * t).cos())
            });
            let sum: f64 = kernel.iter().sum();
            for v in &mut kernel {
                *v /= sum;
            }
            kernel.map(|v| v as f32)
        })
        .collect()
}
fn buffer(n: usize) -> Result<Vec<Frame>> {
    ensure!(
        n <= MAX_FRAMES,
        "stretch buffer exceeds project memory limit"
    );
    let mut out = Vec::new();
    out.try_reserve_exact(n)
        .context("could not reserve audio memory")?;
    out.resize(n, SILENCE);
    Ok(out)
}

fn resample(
    source: &Sample,
    clip: &Clip,
    timeline: Timeline<'_>,
    pitch: f64,
    n: usize,
    progress: &mut impl FnMut(f32) -> bool,
) -> Result<Vec<Frame>> {
    let Content::Audio { speed, reverse, .. } = clip.content else {
        anyhow::bail!("audio clip required")
    };
    let mut out = buffer(n)?;
    let rate = source.rate as f64;
    let from = clip.audio_time(0., timeline) * rate;
    let end = clip.audio_time(clip.length, timeline) * rate;
    let step =
        speed * 2f64.powf((clip.transpose as f64 + pitch) / 12.) * if reverse { -1. } else { 1. };
    let first = from - if reverse { 1. } else { 0. };
    let direct = step.abs() == 1. && (first - first.round()).abs() < 1e-7;
    let filters = if direct { Vec::new() } else { kernels(step) };
    let valid = (from.min(end).floor().max(0.) as usize)
        ..(from.max(end).ceil() as usize).min(source.frames.len());
    for (i, dst) in out.iter_mut().enumerate() {
        if i % 16384 == 0 {
            ensure!(progress(0.35 * i as f32 / n as f32), "stretch cancelled");
        }
        let pos = first + i as f64 * step;
        if pos < -1. || pos >= source.frames.len() as f64 {
            continue;
        }
        if direct {
            let at = pos.round();
            if at >= 0. && valid.contains(&(at as usize)) {
                *dst = source.frames[at as usize];
            }
            continue;
        }
        let base = pos.floor();
        let phase = ((pos - base) * PHASES as f64).round() as usize;
        let start = base as i64 - (TAPS / 2 - 1) as i64;
        for (k, &w) in filters[phase].iter().enumerate() {
            let at = start + k as i64;
            if at >= 0 && valid.contains(&(at as usize)) {
                let x = source.frames[at as usize];
                dst[0] += w * x[0];
                dst[1] += w * x[1];
            }
        }
    }
    Ok(out)
}

/// A shared offset preserves the phase relationship of the two channels.
/// Coarse candidates use a sub-sampled correlation. Refine near the best
/// match at sample resolution, with a small bias toward the ideal timing.
fn align(input: &[Frame], pending: &[Frame], nominal: usize, limit: usize, search: usize) -> usize {
    let mut power = 0f64;
    let stride = (pending.len() / 128).max(1);
    for a in pending.iter().step_by(stride) {
        power += (a[0] * a[0] + a[1] * a[1]) as f64;
    }
    if power < 1e-12 {
        return nominal;
    }
    let score = |at: usize| {
        let mut dot = 0f64;
        let mut energy = 0f64;
        for i in (0..pending.len()).step_by(stride) {
            let a = pending[i];
            let b = input[at + i];
            dot += (a[0] * b[0] + a[1] * b[1]) as f64;
            energy += (b[0] * b[0] + b[1] * b[1]) as f64;
        }
        dot / (power * energy).max(1e-24).sqrt()
            - 0.035 * at.abs_diff(nominal) as f64 / search.max(1) as f64
    };
    let left = nominal.saturating_sub(search);
    let right = (nominal + search).min(limit);
    let step = (search / 160).max(1);
    let mut best = nominal;
    let mut high = score(nominal);
    for at in (left..=right).step_by(step) {
        let value = score(at);
        if value > high {
            best = at;
            high = value;
        }
    }
    if step > 1 {
        for at in best.saturating_sub(step).max(left)..=(best + step).min(right) {
            let value = score(at);
            if value > high {
                best = at;
                high = value;
            }
        }
    }
    best
}
fn stretch(
    input: Vec<Frame>,
    target: usize,
    rate: u32,
    progress: &mut impl FnMut(f32) -> bool,
) -> Result<Vec<Frame>> {
    if input.len() == target {
        return Ok(input);
    }
    let hop = (rate as usize * 24 / 1000).min(input.len().min(target) / 6);
    ensure!(hop >= 8, "clip too short for time stretching");
    let window = hop * 2;
    let search = (rate as usize * 12 / 1000).min(hop);
    let mut out = buffer(target)?;
    out[..window].copy_from_slice(&input[..window]);
    let steps = (target - window).div_ceil(hop);
    let mut prev = 0;
    for j in 1..=steps {
        ensure!(
            progress(0.35 + 0.65 * j as f32 / steps as f32),
            "stretch cancelled"
        );
        // Use u64 here because usize is only 32 bits on the web.
        let distribute = |size: usize| {
            ((j as u64 * (size - window) as u64 + steps as u64 / 2) / steps as u64) as usize
        };
        let at = distribute(target);
        let nominal = distribute(input.len());
        let overlap = prev + window - at;
        let source = align(
            &input,
            &out[at..at + overlap],
            nominal,
            input.len() - window,
            search,
        );
        for i in 0..overlap {
            let w = (0.5 - 0.5 * (PI * (i + 1) as f64 / (overlap + 1) as f64).cos()) as f32;
            for k in 0..2 {
                let old = out[at + i][k];
                out[at + i][k] = old + (input[source + i][k] - old) * w;
            }
        }
        out[at + overlap..at + window].copy_from_slice(&input[source + overlap..source + window]);
        prev = at;
    }
    Ok(out)
}

/// Bake the visible source range into a new asset. Keep the original media,
/// clip ID, mix, channels and proportional fades. Pitch is relative to the
/// current playback rate. Returns the ID of the newly created audio source.
pub fn stretch_audio(
    p: &mut Project,
    clip: Id,
    length: f64,
    pitch: f64,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Id> {
    let c = p.clip(clip)?;
    let Content::Audio {
        asset, channels, ..
    } = c.content
    else {
        anyhow::bail!("select an audio clip")
    };
    let sample = p.assets.get(&asset).context("missing audio source")?;
    let rate = sample.rate;
    let timeline = p.timeline();
    let ratio = timeline.duration(c.beat, c.beat + length) / timeline.duration(c.beat, c.end());
    ensure!(
        (0.25..=4.).contains(&ratio) && c.beat + length <= MAX_BEAT && length >= MIN_BEAT,
        "length must be 25–400% of the current clip"
    );
    ensure!(
        (-12.0..=12.0).contains(&pitch),
        "pitch must be within one octave"
    );
    let pitch_ratio = 2f64.powf(pitch / 12.);
    ensure!(
        (0.25..=4.).contains(&(pitch_ratio * ratio)),
        "combined pitch and stretch ratio must be 25–400%"
    );
    let count =
        |beats: f64| (timeline.frame(c.beat + beats, rate) - timeline.frame(c.beat, rate)) as u64;
    let target = count(length);
    let middle = (count(c.length) as f64 / pitch_ratio).round() as u64;
    ensure!(
        target > 0 && middle > 0 && target <= p.free_frames() as u64 && middle <= MAX_FRAMES as u64,
        "not enough space for stretched audio"
    );
    let input = resample(sample, c, timeline, pitch, middle as usize, &mut progress)?;
    let frames = stretch(input, target as usize, rate, &mut progress)?;
    let name = format!(
        "{} · Stretch",
        c.name.chars().take(180).collect::<String>().trim_end()
    );
    let source = Sample::new(name, rate, frames)?;
    ensure!(progress(1.), "stretch cancelled");
    let asset = p.add_sample(source);
    let c = p.clip_mut(clip)?;
    c.content = Content::Audio {
        asset,
        channels,
        seconds: 0.,
        speed: 1.,
        reverse: false,
    };
    c.length = length;
    c.transpose = 0;
    for f in c.fades.iter_mut().chain(&mut c.fade_offsets) {
        *f *= ratio;
    }
    Ok(asset)
}
