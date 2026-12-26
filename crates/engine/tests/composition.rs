use nowdaw_engine::*;
use serde_json::json;

fn part() -> (Project, Id) {
    let mut p = Project::default();
    let t = p.add_track("Test", Voice::Keys);
    let id = p.id();
    let notes = [(2.5, 65), (0., 62), (1.25, 61), (1.25, 64), (7.5, 42)].map(|(beat, key)| Note {
        beat,
        key,
        length: 0.25,
        velocity: 96,
    });
    p.track_mut(t)
        .unwrap()
        .clips
        .push(Clip::midi(id, "Exercise".into(), 0., 4., notes.to_vec()));
    (p, id)
}
#[test]
fn snapping_uses_audible_pitch_and_preserves_playable_boundaries() {
    for root in 0..12 {
        for scale in Scale::ALL {
            let guide = MusicalKey {
                root,
                scale,
                snap: true,
            };
            for t in [-48, -1, 0, 1, 7, 48] {
                for raw in 0..=127 {
                    let stored = guide.snap_key(raw, t);
                    let pitch = stored as i16 + t as i16;
                    assert!((0..=127).contains(&pitch));
                    assert!(guide.contains(pitch as u8));
                    assert_eq!(stored, guide.snap_key(stored, t));
                }
            }
        }
    }
    let key = MusicalKey::default();
    assert_eq!(key.snap_key(60, 1), 59);
    assert_eq!(key.snap_key(61, 1), 61);
}

#[test]
fn signature_survives_project_and_midi_round_trips() {
    let (mut p, _) = part();
    for root in 0..12 {
        for scale in [Scale::Major, Scale::Minor] {
            p.key = Some(MusicalKey {
                root,
                scale,
                snap: true,
            });
            let mut reader = vec![];
            write_project(&p, &mut reader).unwrap();
            assert_eq!(read_project(&reader[..]).unwrap().key, p.key);
            let mut q = Project::default();
            midi::import(&mut q, "test.mid", &midi::export(&p).unwrap(), 0.).unwrap();
            assert_eq!(
                q.key,
                Some(MusicalKey {
                    root,
                    scale,
                    snap: false
                })
            );
        }
    }
    p.key = Some(MusicalKey {
        root: 2,
        scale: Scale::Dorian,
        snap: false,
    });
    let mut q = Project::default();
    midi::import(&mut q, "test.mid", &midi::export(&p).unwrap(), 0.).unwrap();
    assert_eq!(q.key, None);
}

#[test]
fn note_tools_preserve_source_order_hidden_notes_and_simultaneous_attacks() {
    let (mut p, id) = part();
    let c = p.clip_mut(id).unwrap();
    let original = c.clone();
    c.transform_notes(None, NoteTransform::Legato, 120., None)
        .unwrap();
    assert_eq!(
        c.notes().iter().map(|n| n.length).collect::<Vec<_>>(),
        [1.5, 1.25, 1.25, 1.25, 0.25]
    );
    let hidden = original.notes()[4];
    c.transform_notes(None, NoteTransform::Reverse, 120., None)
        .unwrap();
    assert_eq!(c.notes()[0].beat, 0.);
    assert_eq!(c.notes()[1].beat, 2.75);
    assert_eq!(c.notes()[4], hidden);
    c.transform_notes(
        Some(&[1, 2]),
        NoteTransform::Velocity {
            percent: 200,
            offset: 0,
        },
        120.,
        None,
    )
    .unwrap();
    assert_eq!(c.notes()[1].velocity, 127);
    assert_eq!(c.notes()[0].velocity, 96);
    let op = NoteTransform::Humanize {
        timing_ms: 10.,
        velocity: 16,
        seed: 123,
    };
    let mut a = original.clone();
    let mut b = original.clone();
    a.transform_notes(None, op, 120., None).unwrap();
    b.transform_notes(None, op, 120., None).unwrap();
    assert_eq!(a.notes(), b.notes());
    assert_eq!(a.notes()[2].beat, a.notes()[3].beat);
    assert_ne!(a.notes()[2].beat, original.notes()[2].beat);
    assert!((a.notes()[2].beat - 1.25).abs() <= 0.02);
    assert_eq!(a.notes()[4], hidden);
    assert!(a.notes().iter().all(|n| n.validate().is_ok()));
}

#[test]
fn agent_can_set_scale_and_transform_atomically() {
    let (p, id) = part();
    let mut s = Session::new(p).unwrap();
    let batch: Batch = serde_json::from_value(json!({"ops":[
        {"op":"key_signature","key":{"root":0,"scale":"major","snap":true}},
        {"op":"transform_notes","clip":id,"indices":[2,2],"transform":{"kind":"scale","degrees":2}}
    ]}))
    .unwrap();
    s.apply(&batch).unwrap();
    let c = s.project().clip(id).unwrap();
    assert_eq!(c.notes()[2].key, 64);
    assert_eq!(c.notes()[0].key, 65);
    assert!(s.undo());
    assert_eq!(s.project().key, None);
    for invalid in [
        json!({"op":"key_signature","key":{"root":12,"scale":"major"}}),
        json!({"op":"transform_notes","clip":id,"transform":{"kind":"transpose","semitones":100}}),
        json!({"op":"transform_notes","clip":id,"indices":[100000],"transform":{"kind":"legato"}}),
        json!({"op":"transform_notes","clip":id,"indices":[],"transform":{"kind":"legato"}}),
    ] {
        let ops: Batch = serde_json::from_value(json!({"ops":[batch.ops[0],invalid]})).unwrap();
        assert!(s.apply(&ops).is_err());
        assert_eq!(s.project().key, None);
    }
}

#[test]
fn joining_split_chords_is_lossless_and_stays_editable() {
    let (mut p, id) = part();
    let first = p.clip(id).unwrap().notes()[1];
    let c = p.clip_mut(id).unwrap();
    c.notes_mut().unwrap().push(first);
    c.transpose = 3;
    c.gain_db = -4.;
    c.set_fade(0, 0.2);
    let before = midi::export(&p).unwrap();
    let right = p.split(id, 0.125).unwrap();
    let ids = dsp::consolidate(&mut p, &[id, right], 48000, |_| true).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(p.tracks[0].clips.len(), 1);
    let c = p.clip(ids[0]).unwrap();
    assert_eq!(c.fades[0], 0.2);
    assert_eq!(c.gain_db, -4.);
    assert_eq!(c.notes().len(), 5);
    assert_eq!(
        c.notes()
            .iter()
            .filter(|n| n.beat == 0. && n.key == first.key + 3 && n.length == first.length)
            .count(),
        2
    );
    assert_eq!(midi::export(&p).unwrap(), before);
    p.clip_mut(ids[0]).unwrap().notes_mut().unwrap()[0].velocity = 33;
    p.validate().unwrap();
}

#[test]
fn multitrack_join_keeps_mixed_samples_and_undo_restores_regions() {
    let (mut p, id) = part();
    let right = p.split(id, 2.).unwrap();
    p.tracks[0].mute = true;
    p.bpm = 128.034;
    let t = p.add_track("Test audio", Voice::Audio);
    let a = p.add_sample(
        Sample::new(
            "source".into(),
            8000,
            (0..8000)
                .map(|i| [0.1 * (i as f32 * 0.1).sin(), -0.123])
                .collect(),
        )
        .unwrap(),
    );
    let first = p.add_audio(t, 0.1234, a).unwrap();
    let second = p.add_audio(t, 1.8, a).unwrap();
    let silent = p.add_audio(t, 6., a).unwrap();
    p.clip_mut(silent).unwrap().muted = true;
    let fx = Effect::new(p.id(), FxKind::Drive);
    p.track_mut(t).unwrap().effects.push(fx);
    p.track_mut(t).unwrap().pan = -0.3;
    p.track_mut(t).unwrap().sends[0] = 0.22;
    p.clip_mut(first).unwrap().set_fade(1, 0.8);
    p.clip_mut(first).unwrap().gain_db = -6.;
    let bpm = p.bpm;
    p.clip_mut(second).unwrap().reverse(bpm).unwrap();
    let mut frames = vec![dsp::SILENCE; 22000];
    dsp::Graph::new(&p, 8000).unwrap().render(0, &mut frames);
    let selection = [id, right, first, second, silent];
    let mut doc = vec![];
    write_project(&p, &mut doc).unwrap();
    assert!(dsp::consolidate(&mut p, &selection, 8000, |v| v < 0.75).is_err());
    let mut after = vec![];
    write_project(&p, &mut after).unwrap();
    assert_eq!(doc, after);
    let mut session = Session::new(p).unwrap();
    let ids = session
        .edit("Consolidate", |p| {
            dsp::consolidate(p, &selection, 8000, |_| true)
        })
        .unwrap();
    let result = session.project();
    assert_eq!(ids.len(), 2);
    assert_eq!(result.track(t).unwrap().clips.len(), 2);
    assert!(result.clip(silent).unwrap().muted);
    assert!(result.assets.contains_key(&a));
    let mut joined = vec![dsp::SILENCE; frames.len()];
    dsp::Graph::new(result, 8000)
        .unwrap()
        .render(0, &mut joined);
    let difference = frames
        .iter()
        .flatten()
        .zip(joined.iter().flatten())
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max);
    assert!(difference < 1e-6, "peak error {difference}");
    assert!(session.undo());
    let mut restored = vec![];
    write_project(session.project(), &mut restored).unwrap();
    assert_eq!(doc, restored);
}
