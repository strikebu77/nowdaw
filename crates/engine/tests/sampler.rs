use nowdaw_engine::{dsp::*, *};
use serde_json::json;

fn sample(n: usize) -> Sample {
    Sample::new(
        "Take".into(),
        8000,
        (0..n)
            .map(|i| [((i as f32) * 0.07).sin() * 0.43, 0.19])
            .collect(),
    )
    .unwrap()
}
fn render(p: &Project, n: usize, at: i64) -> Vec<Frame> {
    let mut graph = Graph::new(p, 8000).unwrap();
    let mut out = vec![SILENCE; n];
    for (i, c) in out.chunks_mut(71).enumerate() {
        graph.render(at + (i * 71) as i64, c);
    }
    out
}

#[test]
fn zone_excludes_neighboring_samples_on_both_edges_and_wraps_with_optional_blend() {
    let s = Sample::new(
        "Edges".into(),
        8000,
        vec![[2.; 2], [0.2; 2], [0.3; 2], [0.4; 2], [0.5; 2], [1.; 2]],
    )
    .unwrap();
    let mut z = SampleZone {
        start: 1,
        end: Some(5),
        ..Default::default()
    };
    let read = |z: SampleZone, x: f64| z.reader(&s, 0.).frame(x / 8000.)[0];
    assert_eq!(read(z, 0.), 0.2);
    assert_eq!(read(z, 3.8), 0.5);
    assert_eq!(read(z, 4.1), 0.);
    z.reverse = true;
    assert_eq!(read(z, 0.), 0.5);
    assert_eq!(read(z, 3.8), 0.2);
    z.mode = Playback::Loop;
    assert_eq!(read(z, 4.), 0.5);
    z.crossfade_ms = 0.25;
    assert!((read(z, 3.) - 0.3).abs() < 1e-6);
    assert!((read(z, 4.) - 0.3).abs() < 1e-6);
    z.pan = 1.;
    assert_eq!(z.reader(&s, 0.).frame(0.), [0., 0.5]);
    assert_eq!(z.reader(&s, 12.).duration(), 2. / 8000.);
}

#[test]
fn splitting_a_recording_recreates_the_visible_audio_and_reuses_pcm() {
    for reverse in [false, true] {
        let mut p = Project::default();
        p.master_fx.clear();
        p.set_tempo(
            120.,
            vec![TempoPoint { beat: 1., bpm: 60. }].try_into().unwrap(),
        )
        .unwrap();
        let asset = p.add_sample(sample(20000));
        let track = p.add_track("Capture", Voice::Audio);
        let id = p.add_audio(track, 0., asset).unwrap();
        let (timeline, c) = p.timed_clip(id).unwrap();
        c.trim(0.25, 2.875, timeline).unwrap();
        c.gain_db = -1.;
        if reverse {
            c.reverse(timeline).unwrap();
        }
        let expected = render(&p, 20000, 0);
        let pads = p.sample_clip(id, true).unwrap();
        assert_eq!(p.assets.len(), 1);
        assert!(p.clip(id).unwrap().muted);
        assert_eq!(p.track(pads).unwrap().clips[0].notes().len(), 8);
        let output = render(&p, 20000, 0);
        for (i, (a, b)) in output.iter().zip(&expected).enumerate() {
            assert!(
                (a[0] - b[0]).abs() < 0.000002 && (a[1] - b[1]).abs() < 0.000002,
                "{i}: {a:?} vs {b:?}"
            );
        }
        assert_eq!(render(&p, 1234, 7345), output[7345..8579]);
        p.remove_track(track).unwrap();
        assert_eq!(p.asset_usage()[&asset], 8);
        p.retain_used_audio();
        let mut file = vec![];
        write_project(&p, &mut file).unwrap();
        let q = read_project(&file[..]).unwrap();
        assert_eq!(
            p.track(pads).unwrap().instrument.pads,
            q.track(pads).unwrap().instrument.pads
        );
        assert_eq!(output, render(&q, 20000, 0));
    }
}

#[test]
fn gated_sampler_one_shot_and_loop_obey_note_length_tuning_and_channel_controls() {
    let mut p = Project::default();
    p.master_fx.clear();
    let asset = p.add_sample(sample(8000));
    let t = p.add_track("Sampler", Voice::Sampler);
    let id = p.id();
    let track = p.track_mut(t).unwrap();
    track.volume_db = 0.;
    track.instrument.attack = 0.;
    track.instrument.release = 0.;
    track.clips.push(Clip::midi(
        id,
        "A".into(),
        0.,
        1.,
        vec![Note {
            beat: 0.,
            length: 0.01,
            key: 72,
            velocity: 127,
        }],
    ));
    let mut zone = SampleZone {
        start: 100,
        end: Some(1300),
        channels: Channels::Right,
        ..Default::default()
    };
    p.map_sample(t, None, Some(asset), Some(zone)).unwrap();
    let gated = render(&p, 800, 0);
    assert_eq!(gated[10], [0.19; 2]);
    assert_eq!(gated[60], SILENCE);
    zone.mode = Playback::OneShot;
    p.map_sample(t, None, Some(asset), Some(zone)).unwrap();
    let hit = render(&p, 800, 0);
    assert_eq!(hit[599], [0.19; 2]);
    assert_eq!(hit[600], SILENCE);
    p.clip_mut(id).unwrap().notes_mut().unwrap()[0].length = 1.;
    zone.mode = Playback::Loop;
    zone.tune = -12.;
    zone.channels = Channels::Stereo;
    p.map_sample(t, None, Some(asset), Some(zone)).unwrap();
    let looped = render(&p, 3900, 0);
    assert_eq!(looped[..1200], looped[1200..2400]);
    assert_eq!(looped[0], p.assets[&asset].frames[100]);
}

#[test]
fn agent_sample_zones_are_checked_and_reversible() {
    let mut p = Project::default();
    let asset = p.add_sample(sample(6000));
    let track = p.add_track("Kit", Voice::Drums);
    let mut session = Session::new(p).unwrap();
    let batch = |end: usize| {
        serde_json::from_value(json!({"ops":[{"op":"map_sample","track":track,"key":38,"asset":asset,"zone":{"start":500,"end":end,"mode":"one_shot"}}]})).unwrap()
    };
    assert!(session.apply_json(batch(400)).is_err());
    assert!(session.apply_json(batch(9000)).is_err());
    assert_eq!(session.revision(), 0);
    session.apply_json(batch(5500)).unwrap();
    assert_eq!(session.project().asset_usage()[&asset], 1);
    assert!(session.undo());
    assert!(session.project().asset_usage().is_empty());
}
