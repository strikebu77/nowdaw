use nowdaw_engine::{dsp::*, *};

fn map() -> TempoMap {
    vec![
        TempoPoint { beat: 1., bpm: 60. },
        TempoPoint {
            beat: 3.,
            bpm: 180.,
        },
        TempoPoint {
            beat: 4.25,
            bpm: 90.,
        },
    ]
    .try_into()
    .unwrap()
}

fn audio() -> (Project, Id) {
    let mut p = Project::default();
    p.master_fx.clear();
    let track = p.add_track("Source", Voice::Audio);
    p.track_mut(track).unwrap().volume_db = 0.;
    let samples = (0..24000)
        .map(|i| [((i as f32) * 0.0043).sin() * 0.54; 2])
        .collect();
    let asset = p.add_sample(Sample::new("Test".into(), 8000, samples).unwrap());
    let clip = p.add_audio(track, 0., asset).unwrap();
    (p, clip)
}
fn render(p: &Project, n: usize, chunk: usize) -> Vec<Frame> {
    let mut g = Graph::new(p, 8000).unwrap();
    let mut data = vec![SILENCE; n];
    for (i, s) in data.chunks_mut(chunk).enumerate() {
        g.render((i * chunk) as i64, s);
    }
    data
}

#[test]
fn tempo_map_is_bidirectional_and_validated() {
    let map = map();
    let t = map.timeline(120.);
    for (beat, seconds) in [
        (-2., -1.),
        (0., 0.),
        (1., 0.5),
        (1.5, 1.),
        (3., 2.5),
        (3.75, 2.75),
        (5., 3. + 5. / 12.),
    ] {
        assert!((t.seconds(beat) - seconds).abs() < 1e-10);
        assert!((t.beat(seconds) - beat).abs() < 1e-10);
    }
    for i in -1000..15000 {
        let beat = i as f64 / 480.;
        assert!((t.beat(t.seconds(beat)) - beat).abs() < 1e-9);
        let frame = t.frame(beat, 44100);
        assert_eq!(frame, t.frame(t.frame_beat(frame, 44100), 44100));
    }
    for beats in [
        vec![0.],
        vec![-1.],
        vec![2., 1.],
        vec![4., 4.],
        vec![MAX_BEAT + 0.1],
    ] {
        assert!(
            TempoMap::try_from(
                beats
                    .into_iter()
                    .map(|beat| TempoPoint { beat, bpm: 90. })
                    .collect::<Vec<_>>()
            )
            .is_err()
        );
    }
    assert!(serde_json::from_str::<TempoMap>(r#"[{"beat":1,"bpm":0}]"#).is_err());
}

#[test]
fn tempo_edit_preserves_audio_seconds_fades_and_sample_accurate_cuts() {
    let (mut p, clip) = audio();
    p.clip_mut(clip).unwrap().fades = [2.5, 2.3];
    let expected = render(&p, 24500, 256);
    p.set_tempo(120., map()).unwrap();
    p.validate().unwrap();
    assert_eq!(p.timeline().frame(p.clip(clip).unwrap().end(), 8000), 24000);
    assert_eq!(render(&p, 24500, 113), expected);
    let next = p.split(clip, 1.08391).unwrap();
    p.split(next, 2.9216).unwrap();
    assert_eq!(render(&p, 24500, 201), expected);
    let mut bytes = Vec::new();
    write_project(&p, &mut bytes).unwrap();
    let mut q = read_project(bytes.as_slice()).unwrap();
    assert_eq!(p.tempo_changes, q.tempo_changes);
    assert_eq!(render(&q, 24500, 53), expected);
    let mut rev = audio().0;
    rev.set_tempo(120., map()).unwrap();
    let (time, c) = rev.timed_clip(clip).unwrap();
    c.reverse(time).unwrap();
    let reversed = render(&rev, 24000, 137);
    rev.split(clip, 2.46).unwrap();
    assert_eq!(render(&rev, 24000, 211), reversed);
    q.set_tempo(120., TempoMap::default()).unwrap();
    assert_eq!(q.timeline().frame(q.clip(clip).unwrap().length, 8000), 4671);
}
#[test]
fn moving_recorded_audio_across_tempos_keeps_duration_but_midi_follows_the_grid() {
    let (mut p, id) = audio();
    p.set_tempo(120., map()).unwrap();
    let expected = render(&p, 24000, 256);
    p.move_clip(id, p.tracks[0].id, 3., false).unwrap();
    let c = p.clip(id).unwrap();
    assert!((p.timeline().duration(3., c.end()) - 3.).abs() < 1e-12);
    let first = p.timeline().frame(3., 8000) as usize;
    assert_eq!(render(&p, first + 24000, 73)[first..], expected);
    let range = Region { start: 1., end: 3. };
    let bounce = Bounce {
        rate: 8000,
        tail: 0.,
        range: Some(range),
        ..Default::default()
    };
    assert_eq!(bounce.bounds(&p).unwrap(), (4000, 16000));
    let t = p.add_track("Keys", Voice::Keys);
    Edit::Midi {
        track: t,
        beat: 0.,
        length: 5.,
        name: "Test".into(),
        notes: vec![
            Note {
                beat: 1.75,
                length: 0.25,
                key: 60,
                velocity: 87,
            },
            Note {
                beat: 3.25,
                length: 0.5,
                key: 62,
                velocity: 87,
            },
        ],
    }
    .apply(&mut p)
    .unwrap();
    let bytes = midi::export(&p).unwrap();
    let mut imported = Project::default();
    midi::import(&mut imported, "map.mid", &bytes, 0.).unwrap();
    assert_eq!(imported.bpm, 120.);
    for (a, b) in p
        .tempo_changes
        .points()
        .zip(imported.tempo_changes.points())
    {
        assert_eq!(a.beat, b.beat);
        assert!((a.bpm - b.bpm).abs() < 0.001);
    }
    assert_eq!(imported.tempo_changes.points().len(), 3);
    let samples = render(&imported, 21000, 193);
    assert!(samples[..10000].iter().all(|s| *s == SILENCE));
    assert!(
        samples[10000..10100]
            .iter()
            .flatten()
            .any(|v| v.abs() > 0.0001)
    );
    let original = imported.tempo_changes.clone();
    midi::import(&mut imported, "more.mid", &bytes, 4.).unwrap();
    assert_eq!(original, imported.tempo_changes);
}
