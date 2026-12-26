use nowdaw_engine::{dsp::*, *};
use std::sync::Arc;

fn tone(rate: u32) -> (Project, Id, Id) {
    let mut p = Project::default();
    p.bpm = 120.;
    let t = p.add_track("Test", Voice::Audio);
    let sample = Sample::new(
        "Tone".into(),
        rate,
        (0..rate)
            .map(|i| {
                let v = (std::f64::consts::TAU * 440. * i as f64 / rate as f64).sin() as f32 * 0.6;
                [v, -0.5 * v]
            })
            .collect(),
    )
    .unwrap();
    let id = p.add_sample(sample);
    let clip = p.add_audio(t, 0., id).unwrap();
    (p, clip, id)
}

#[test]
fn independent_pitch_and_time_preserve_stereo_phase() {
    for rate in [8000, 44100, 48000] {
        for (length, pitch, expected) in [
            (3., 0., 440.),
            (2., 12., 880.),
            (1.5, -12., 220.),
            (1., 0., 440.),
            (2., 0.5, 452.89),
        ] {
            let (mut p, clip, original) = tone(rate);
            let frames = p.assets[&original].frames.clone();
            let mut last = 0.;
            let id = stretch_audio(&mut p, clip, length, pitch, |n| {
                assert!((last..=1.).contains(&n));
                last = n;
                true
            })
            .unwrap();
            assert_eq!(last, 1.);
            assert_ne!(id, original);
            assert!(Arc::ptr_eq(&frames, &p.assets[&original].frames));
            let out = &p.assets[&id].frames;
            assert_eq!(out.len(), beat_frame(length, p.bpm, rate) as usize);
            let crossings = out
                .windows(2)
                .filter(|pair| pair[0][0] <= 0. && pair[1][0] > 0.)
                .count();
            let hz = crossings as f64 * rate as f64 / out.len() as f64;
            assert!(
                (hz - expected).abs() < 3.1,
                "{rate} Hz, {length} beats, {pitch} semitones: {hz} Hz"
            );
            assert!(
                out.iter()
                    .all(|[l, r]| l.abs() <= 0.68 && (l + 2. * r).abs() < 0.00001)
            );
            let rms = (out.iter().map(|f| f[0] * f[0]).sum::<f32>() / out.len() as f32).sqrt();
            assert!((0.38..=0.46).contains(&rms), "{rate}, {pitch}: rms {rms}");
            p.validate().unwrap();
        }
    }
}

#[test]
fn starting_phase_trims_reverse_channels_and_fades_survive_baking() {
    let (mut p, clip, original) = tone(8000);
    let bpm = p.bpm;
    let c = p.clip_mut(clip).unwrap();
    c.trim(0.5, 1.5, bpm).unwrap();
    c.reverse(bpm).unwrap();
    c.fades = [0.2, 0.1];
    c.fade_offsets = [0.1, 0.05];
    c.gain_db = -6.;
    if let Content::Audio { channels, .. } = &mut c.content {
        *channels = Channels::Right;
    }
    let id = stretch_audio(&mut p, clip, 1., 0., |_| true).unwrap();
    let source = &p.assets[&original].frames;
    let out = &p.assets[&id].frames;
    assert!(out.iter().eq(source[2000..6000].iter().rev()));
    let c = p.clip(clip).unwrap();
    assert!(matches!(
        c.content,
        Content::Audio {
            reverse: false,
            channels: Channels::Right,
            ..
        }
    ));
    assert_eq!(c.gain_db, -6.);
    assert_eq!(c.beat, 0.5);
    stretch_audio(&mut p, clip, 1.5, 0., |_| true).unwrap();
    let c = p.clip(clip).unwrap();
    assert!((c.fades[0] - 0.3).abs() < 1e-8 && (c.fade_offsets[1] - 0.075).abs() < 1e-8);
    p.validate().unwrap();
}

#[test]
fn cancellation_and_invalid_inputs_preserve_project() {
    let (mut p, clip, original) = tone(44100);
    let before = serde_json::to_value(&p).unwrap();
    for (length, pitch) in [(0., 0.), (2., 12.1), (6., 12.), (f64::NAN, 0.)] {
        assert!(stretch_audio(&mut p, clip, length, pitch, |_| true).is_err());
    }
    for stop in [0., 0.2, 0.5, 1.] {
        let r = stretch_audio(&mut p, clip, 3., 0., |n| n < stop);
        assert!(r.unwrap_err().to_string().contains("cancelled"));
    }
    assert_eq!(p.assets.len(), 1);
    assert!(p.assets.contains_key(&original));
    assert_eq!(before, serde_json::to_value(&p).unwrap());
}

#[test]
fn exact_end_frame_at_fractional_tempo() {
    let (mut p, clip, _) = tone(44100);
    p.bpm = 127.354;
    p.clip_mut(clip).unwrap().beat = 1.7708;
    let id = stretch_audio(&mut p, clip, 1.337, 0., |_| true).unwrap();
    let c = p.clip(clip).unwrap();
    assert_eq!(
        p.assets[&id].frames.len() as i64,
        beat_frame(c.end(), p.bpm, 44100) - beat_frame(c.beat, p.bpm, 44100)
    );
}
