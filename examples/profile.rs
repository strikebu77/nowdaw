//! Offline throughput or synthetic callback timing. No devices or disk I/O.
use anyhow::{Result, ensure};
use nowdaw_engine::{dsp::*, *};
use std::time::Instant;

fn main() -> Result<()> {
    let callbacks = std::env::args().skip(1).any(|s| s == "--callbacks");
    if !callbacks {
        profile_waveform();
    }
    for copies in [1, 4, 8] {
        let mut p = starter();
        let originals: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
        for _ in 1..copies {
            for &track in &originals {
                Edit::DuplicateTrack { track }.apply(&mut p)?;
            }
        }
        // Keep the master out of hard limiting at larger counts.
        p.master_db -= 20. * (copies as f32).log10();
        if callbacks {
            profile_callback(&p)?;
            continue;
        }
        let settings = Bounce::default();
        let (_, n) = settings.bounds(&p)?;
        let build = Instant::now();
        let mut graph = Graph::new(&p, settings.rate)?;
        let compile = build.elapsed().as_secs_f64() * 1000.;
        let mut elapsed = 0u64;
        let mut peak = 0.0_f32;
        let start = Instant::now();
        settings.stream(
            &mut graph,
            |_| true,
            |frames| {
                elapsed += frames.len() as u64;
                for x in frames.iter().flatten() {
                    ensure!(x.is_finite(), "non-finite sample");
                    peak = peak.max(x.abs());
                }
                Ok(())
            },
        )?;
        let secs = start.elapsed().as_secs_f64();
        ensure!(elapsed == n && peak > 0.01, "empty or incomplete render");
        let duration = n as f64 / settings.rate as f64;
        println!(
            "{:2} tracks | {:.1} ms compile | {:.2} s of audio in {:.3} s | {:.1}× realtime | {:.1} dBFS peak",
            p.tracks.len(),
            compile,
            duration,
            secs,
            duration / secs,
            to_db(peak)
        );
    }
    Ok(())
}

/// Time the same transport and audio callback the drivers invoke, feeding
/// consecutive 128-frame buffers without sleeping between calls. Include the
/// first block, all note onsets, silent regions and the final effect tails.
fn profile_callback(p: &Project) -> Result<()> {
    const SIZE: usize = 128;
    let settings = Bounce::default();
    let (_, n) = settings.bounds(p)?;
    let count = (n as usize).div_ceil(SIZE);
    let period = SIZE as f64 / settings.rate as f64;
    let (mut client, mut rt) = nowdaw::audio::pair(Graph::new(p, settings.rate)?);
    let mut times = Vec::with_capacity(count);
    let mut block = [SILENCE; SIZE];
    let mut peak = 0.0_f32;
    client.transport(0., true, None)?;
    for _ in 0..count {
        let start = Instant::now();
        rt.process(&mut block);
        times.push(start.elapsed().as_secs_f64());
        for sample in block.iter().flatten() {
            ensure!(sample.is_finite(), "non-finite sample");
            peak = peak.max(sample.abs());
        }
    }
    ensure!(
        peak > 0.01 && client.errors() == 0 && client.synced(),
        "callback did not produce valid audio"
    );
    times.sort_unstable_by(f64::total_cmp);
    let percentile = |q: usize| times[(count * q).div_ceil(100) - 1] * 1000.;
    let slow = times.iter().filter(|&&t| t > period).count();
    println!(
        "{:2} tracks | {count} × {SIZE} frames | p50 {:.3} ms | p99 {:.3} ms | max {:.3} ms | {slow} over {:.3} ms",
        p.tracks.len(),
        percentile(50),
        percentile(99),
        percentile(100),
        period * 1000.
    );
    Ok(())
}

fn profile_waveform() {
    use std::hint::black_box;
    let frames = vec![[0.25, -0.5]; 48000 * 120];
    let start = Instant::now();
    let mut waveform = Waveform::default();
    for chunk in (0..frames.len()).step_by(800) {
        waveform.extend(&frames[..(chunk + 800).min(frames.len())]);
    }
    let build = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let width = 1440;
    for _ in 0..100 {
        for x in 0..width {
            black_box(waveform.peak(
                &frames,
                x * frames.len() / width,
                (x + 1) * frames.len() / width,
                Channels::Stereo,
            ));
        }
    }
    let view = start.elapsed().as_secs_f64() * 1000. / 100.;
    println!(
        "120 s stereo waveform | {build:.2} ms incremental build | {view:.3} ms per {width}-column peak query"
    );
}
