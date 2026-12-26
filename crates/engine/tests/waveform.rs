use nowdaw_engine::{Channels, Frame, Sample, Waveform};

fn inputs() -> Vec<Frame> {
    (0..523117)
        .map(|i| {
            [
                ((i * 31) % 257) as f32 / 1900. - 0.03,
                ((i * 73) % 479) as f32 / 1600. - 0.21,
            ]
        })
        .collect()
}
fn direct(frames: &[Frame], from: usize, to: usize, c: Channels) -> [f32; 2] {
    let mut range = [0f32; 2];
    let end = to.min(frames.len());
    for x in &frames[from.min(end)..end] {
        for y in c.map(*x) {
            range[0] = range[0].min(y);
            range[1] = range[1].max(y);
        }
    }
    range
}

#[test]
fn growing_peaks_match_pcm_at_block_boundaries_and_partial_frames() {
    let mut pcm = inputs();
    pcm[128] = [-1., 0.9];
    pcm[65535] = [0.8, -0.7];
    pcm[65536] = [-0.2, 0.89];
    pcm[490001] = [-0.97, 0.97];
    let mut wave = Waveform::default();
    for end in [
        0,
        1,
        79,
        127,
        128,
        129,
        255,
        1019,
        1024,
        1139,
        8192,
        65536,
        65538,
        pcm.len(),
    ] {
        let data = &pcm[..end];
        wave.extend(data);
        for c in [Channels::Left, Channels::Right, Channels::Stereo] {
            for (from, to) in [
                (0, end),
                (128, end),
                (129, end),
                (500, 1),
                (34, 117),
                (65536, end),
                (13, 65535),
                (47, 65536),
                (97, end + 20),
                (end.saturating_sub(3), end + 3),
            ] {
                assert_eq!(
                    wave.peak(data, from, to, c),
                    direct(data, from, to, c),
                    "{end} {from} {to}"
                );
            }
        }
    }
}
#[test]
fn cached_and_direct_envelopes_agree_for_scrub_zoom_and_reverse() {
    let frames = inputs();
    let sample = Sample::new("source".into(), 48000, frames.clone()).unwrap();
    let mut check = 0;
    for i in 0..293usize {
        let from = (i * 4563) % frames.len();
        let to = from + (i * 19 + 3) % 18713;
        let a = (from as f64 + 0.125) / 48000.;
        let b = (to as f64 - 0.125) / 48000.;
        let expected = direct(&frames, from, to, Channels::Stereo);
        assert_eq!(sample.peak(a, b), expected);
        assert_eq!(sample.peak(b, a), expected);
        check += 1;
    }
    assert_eq!(check, 293);
}
