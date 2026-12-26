use nowdaw_engine::{dsp::*, *};
use std::f64::consts::TAU;

fn test_graph(rate: u32, frames: Vec<Frame>) -> (Graph, Bounce) {
    let mut p = Project::default();
    p.master_fx.clear();
    let track = p.add_track("Line", Voice::Audio);
    p.track_mut(track).unwrap().volume_db = 0.;
    let id = p.add_sample(Sample::new("Tone".into(), rate, frames).unwrap());
    p.add_audio(track, 0., id).unwrap();
    let graph = Graph::new(&p, rate).unwrap();
    (
        graph,
        Bounce {
            rate,
            tail: 0.,
            format: WavFormat::Float32,
            range: None,
        },
    )
}

#[test]
fn stereo_reference_gain_matches_the_file_and_leaves_playback_alone() {
    for rate in [44100, 48000, 96000] {
        let tone = (0..rate * 4)
            .map(|i| {
                let x = (0.1 * (i as f64 * 1000. * TAU / rate as f64).sin()) as f32;
                [x, -x]
            })
            .collect();
        let (mut graph, bounce) = test_graph(rate, tone);
        let analysis = bounce.analyze(&mut graph, |_| true).unwrap();
        assert_eq!(analysis.frames, rate as u64 * 4);
        assert!(
            (analysis.integrated_lufs.unwrap() + 20.).abs() < 0.15,
            "{analysis:?}"
        );
        assert!(analysis.loudness_range_lu.unwrap().abs() < 0.15);
        assert_eq!(analysis.correlation, Some(-1.));
        assert!((analysis.rms[0] - 0.1 / 2f64.sqrt()).abs() < 1e-6);
        assert!(analysis.dc[0].abs() < 1e-8);
        let gain = analysis.match_gain(-14., -1.).unwrap().unwrap();
        let wav = bounce
            .write_gain(&mut graph, Vec::new(), gain, |_| true)
            .unwrap();
        let mix = decode_audio("gain.wav", wav).unwrap();
        let (mut after, _) = test_graph(rate, mix.frames.to_vec());
        let changed = bounce.analyze(&mut after, |_| true).unwrap();
        assert!((changed.integrated_lufs.unwrap() + 14.).abs() < 0.15);
        let before = bounce.analyze(&mut graph, |_| true).unwrap();
        assert_eq!(before.peak, analysis.peak);
        let gain = before.match_gain(-5., -15.).unwrap().unwrap();
        assert!((before.max_dbtp().unwrap() + gain + 15.).abs() < 1e-8);
    }
}

#[test]
fn intersample_overload_at_the_final_frame_is_measured() {
    let mut signal = vec![SILENCE; 48000];
    signal[47998] = [0.95, 1.1];
    signal[47999] = [0.95, -1.1];
    let (mut graph, bounce) = test_graph(48000, signal);
    let a = bounce.analyze(&mut graph, |_| true).unwrap();
    assert_eq!(a.frames, 48000);
    assert_eq!(a.over_range_frames, 2);
    assert_eq!(a.peak, [0.95, 1.1]);
    assert!(a.true_peak[0] > 1., "{a:?}");
    assert!(a.true_peak[1] >= a.peak[1] as f64);
    assert_eq!(a.loudness_range_lu, None);
}

#[test]
fn insufficient_or_gated_audio_has_no_loudness_and_cancellation_stops_the_pass() {
    for frames in [vec![SILENCE; 192000], vec![[0.25, 0.]; 4800]] {
        let (mut graph, bounce) = test_graph(48000, frames);
        let a = bounce.analyze(&mut graph, |_| true).unwrap();
        assert_eq!(a.integrated_lufs, None);
        assert_eq!(a.loudness_range_lu, None);
        assert_eq!(a.correlation, None);
        assert_eq!(a.match_gain(-14., -1.).unwrap(), None);
        assert!(a.match_gain(-14., 1.).is_err());
        assert!(bounce.analyze(&mut graph, |_| false).is_err());
        assert!(
            bounce
                .write_gain(&mut graph, Vec::new(), f64::NAN, |_| true)
                .is_err()
        );
    }
}
