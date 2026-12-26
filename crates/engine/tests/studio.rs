use nowdaw_engine::{dsp::*, *};
use serde_json::json;

fn audio() -> Project {
    let mut p = Project::default();
    let t = p.add_track("Capture", Voice::Audio);
    let sample = Sample::new(
        "Take".into(),
        8000,
        (0..8000).map(|i| [i as f32 / 16000., -0.25]).collect(),
    )
    .unwrap();
    let id = p.add_sample(sample);
    p.add_audio(t, 0., id).unwrap();
    p.track_mut(t).unwrap().volume_db = 0.;
    p.master_fx.clear();
    p
}
fn render(p: &Project, n: usize) -> Vec<Frame> {
    let mut graph = Graph::new(p, 8000).unwrap();
    let mut out = vec![SILENCE; n];
    graph.render(0, &mut out);
    out
}
fn midi() -> Project {
    let mut p = Project::default();
    let t = p.add_track("Keys", Voice::Keys);
    let id = p.id();
    p.track_mut(t).unwrap().clips.push(Clip::midi(
        id,
        "Chord".into(),
        0.,
        8.,
        vec![
            Note {
                beat: 0.25,
                length: 1.75,
                key: 60,
                velocity: 100,
            },
            Note {
                beat: 0.5,
                length: 3.,
                key: 67,
                velocity: 54,
            },
        ],
    ));
    p
}
#[test]
fn failed_batch_rolls_back_and_revision_survives_undo() {
    let mut s = Session::new(Project::default()).unwrap();
    let mut b:Batch=serde_json::from_value(json!({"ops":[{"op":"add_track","voice":"bass","name":"Bass"},{"op":"mix","track":2,"pan":1.1}],"if_revision":0})).unwrap();
    assert!(s.apply(&b).is_err());
    assert_eq!(s.revision(), 0);
    assert!(!s.dirty());
    assert!(s.project().tracks.is_empty());
    b.ops.pop();
    b.dry_run = true;
    assert_eq!(s.apply(&b).unwrap(), vec![Some(2)]);
    assert!(!s.undo());
    b.dry_run = false;
    assert_eq!(s.apply(&b).unwrap(), vec![Some(2)]);
    assert!(s.dirty());
    assert!(s.undo());
    assert!(!s.dirty());
    assert!(s.apply(&b).is_err());
    assert!(s.redo());
    assert_eq!(s.project().tracks[0].name, "Bass");
    assert_eq!(s.revision(), 3);
    assert!(
        serde_json::from_value::<Batch>(json!({"ops":[{"op":"mix","track":2,"pna":0.1}]})).is_err()
    );
}
#[test]
fn gesture_previews_are_relative_to_initial_state() {
    let mut s = Session::new(midi()).unwrap();
    s.begin("drag");
    for n in 1..=12 {
        s.preview(|p| {
            p.tracks[0].clips[0].beat += n as f64;
            Ok(())
        })
        .unwrap();
    }
    s.finish();
    assert_eq!(s.project().end(), 20.);
    s.mark_saved();
    s.begin("cancelled");
    s.preview(|p| p.set_bpm(81.)).unwrap();
    s.cancel();
    assert!(!s.dirty());
    assert!(s.undo());
    assert_eq!(s.project().end(), 8.);
    assert!(!s.undo());
    assert!(s.redo());
    assert!(!s.dirty());
}
#[test]
fn split_and_trim_preserve_the_original_sound() {
    for mut p in [audio(), midi()] {
        let original = render(&p, 16000);
        let id = p.tracks[0].clips[0].id;
        assert!(p.split(id, 0.).is_err());
        let next = p.split(id, 1.).unwrap();
        assert_eq!(p.clip(next).unwrap().beat, 1.);
        assert_eq!(render(&p, 16000), original);
        let bpm = p.bpm;
        p.clip_mut(next).unwrap().trim(1.25, 1.75, bpm).unwrap();
        let changed = render(&p, 16000);
        assert!(changed[4000..5000].iter().all(|s| *s == SILENCE));
        assert_eq!(&changed[5000..7000], &original[5000..7000]);
    }
}
#[test]
fn reversed_and_resampled_pcm_is_sample_accurate() {
    let mut p = audio();
    let original = render(&p, 8000);
    p.tracks[0].clips[0].reverse(p.bpm).unwrap();
    let reversed = render(&p, 8000);
    assert!(original.iter().eq(reversed.iter().rev()));
    p.set_bpm(60.).unwrap();
    assert_eq!(p.end(), 1.);
    assert_eq!(render(&p, 8000), reversed);
    p.tracks[0].clips[0].reverse(p.bpm).unwrap();
    let mut out = vec![SILENCE; 16000];
    Graph::new(&p, 16000).unwrap().render(0, &mut out);
    assert!(out.iter().step_by(2).eq(original.iter()));
}
#[test]
fn automation_mute_solo_and_pan_reach_the_mix() {
    let mut p = audio();
    let track = &mut p.tracks[0];
    track.pan = 1.;
    track.automation[0] = vec![
        Point {
            beat: 0.,
            value: 0.,
        },
        Point {
            beat: 2.,
            value: -12.,
        },
    ];
    let out = render(&p, 8000);
    assert_eq!(out[4000][0], 0.);
    assert!((out[4000][1] + 0.25 * db(-6.)).abs() < 0.00001);
    let other = p.add_track("Other", Voice::Bass);
    p.track_mut(other).unwrap().solo = true;
    assert!(render(&p, 8000).iter().all(|s| *s == SILENCE));
    p.tracks[0].solo = true;
    p.tracks[0].mute = true;
    assert!(render(&p, 8000).iter().all(|s| *s == SILENCE));
}
#[test]
fn portable_session_round_trip_rejects_truncation_and_invalid_ids() {
    let mut p = audio();
    let mut file = vec![];
    write_project(&p, &mut file).unwrap();
    let recovered = read_project(&file[..]).unwrap();
    assert_eq!(render(&p, 8000), render(&recovered, 8000));
    assert_eq!(
        serde_json::to_string(&p).unwrap(),
        serde_json::to_string(&recovered).unwrap()
    );
    for end in [0, 4, 11, file.len() - 1] {
        assert!(read_project(&file[..end]).is_err());
    }
    file.push(0);
    assert!(read_project(&file[..]).is_err());
    p.tracks[0].clips[0].id = p.tracks[0].id;
    assert!(write_project(&p, vec![]).is_err());
}
#[test]
fn midi_round_trip_preserves_time_notes_and_markers() {
    let mut p = midi();
    p.set_bpm(100.).unwrap();
    p.meter = Meter { beats: 7, unit: 8 };
    p.markers.push(Marker {
        beat: 1.25,
        name: "B".into(),
    });
    let data = midi::export(&p).unwrap();
    let mut q = Project::default();
    midi::import(&mut q, "test.mid", &data, 0.).unwrap();
    assert_eq!(q.tracks[0].clips[0].notes(), p.tracks[0].clips[0].notes());
    assert_eq!(q.markers, p.markers);
    assert_eq!(q.meter, p.meter);
    assert_eq!(q.bpm, p.bpm);
}
#[test]
fn offline_and_realtime_graphs_agree_including_inserts_and_sends() {
    let mut p = midi();
    for kind in FxKind::BUILTINS {
        let id = p.id();
        p.tracks[0].effects.push(Effect::new(id, kind));
    }
    p.tracks[0].sends = [0.35, 0.27];
    let mut live = Graph::new(&p, 8000).unwrap();
    let mut out = vec![SILENCE; 32000];
    for (i, c) in out.chunks_mut(107).enumerate() {
        live.render((i * 107) as i64, c);
    }
    assert!(out.iter().flatten().any(|x| x.abs() > 0.001));
    for format in [WavFormat::Pcm16, WavFormat::Pcm24, WavFormat::Float32] {
        let options = Bounce {
            rate: 8000,
            format,
            range: None,
            tail: 0.,
        };
        let wav = options
            .write(&mut Graph::new(&p, 8000).unwrap(), vec![], |_| true)
            .unwrap();
        let result = decode_audio("render.wav", wav).unwrap();
        assert_eq!(result.frames.len(), out.len());
        let max_err = out
            .iter()
            .flatten()
            .zip(result.frames.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0., f32::max);
        assert!(
            max_err
                < match format {
                    WavFormat::Pcm16 => 0.00005,
                    WavFormat::Pcm24 => 0.0000002,
                    WavFormat::Float32 => 0.00000001,
                },
            "{format:?} {max_err}"
        );
    }
}
#[test]
fn range_tail_never_leaks_following_material() {
    let p = audio();
    let options = Bounce {
        rate: 8000,
        format: WavFormat::Float32,
        range: Some(Region {
            start: 0.5,
            end: 1.,
        }),
        tail: 0.25,
    };
    let wav = options
        .write(&mut Graph::new(&p, 8000).unwrap(), vec![], |_| true)
        .unwrap();
    let result = decode_audio("test.wav", wav).unwrap();
    assert_eq!(result.frames.len(), 4000);
    assert_eq!(result.frames[0], render(&p, 2001)[2000]);
    assert!(result.frames[2000..].iter().all(|f| *f == SILENCE));
}
#[test]
fn the_starter_project_is_playable_and_portable() {
    let p = starter();
    p.validate().unwrap();
    let mut bytes = vec![];
    write_project(&p, &mut bytes).unwrap();
    let loaded = read_project(&bytes[..]).unwrap();
    assert_eq!(loaded.tracks.len(), 7);
    let mut graph = Graph::new(&loaded, 48000).unwrap();
    let mut samples = vec![SILENCE; 96000];
    graph.render(beat_frame(52., p.bpm, 48000), &mut samples);
    let peak = samples.iter().flatten().map(|x| x.abs()).fold(0., f32::max);
    assert!((0.2..=1.).contains(&peak));
}

#[test]
fn repeated_project_saves_retain_subgrid_timing_exactly() {
    let mut p = starter();
    let mut notes = Vec::new();
    for frame in (1..=1048576).step_by(1137) {
        notes.push(Note {
            beat: dsp::frame_beat(frame, p.bpm, 44100),
            length: 1. / 3.,
            key: 60,
            velocity: 85,
        });
    }
    let id = p.id();
    p.tracks[2]
        .clips
        .push(Clip::midi(id, "Free timing".into(), 0., 45., notes));
    let mut first = Vec::new();
    write_project(&p, &mut first).unwrap();
    let restored = read_project(&first[..]).unwrap();
    let mut again = Vec::new();
    write_project(&restored, &mut again).unwrap();
    assert!(
        first == again,
        "time and PCM must be stable across save, open, save"
    );
}

#[test]
fn extending_midi_at_the_left_creates_editable_space_without_moving_notes() {
    let source = Note {
        beat: 1.,
        length: 0.5,
        key: 55,
        velocity: 85,
    };
    let mut c = Clip::midi(42, "Test".into(), 4., 4., vec![source]);
    c.trim(2., 8., 120.).unwrap();
    assert_eq!(c.beat + c.notes()[0].beat - c.offset(), 5.);
    c.notes_mut().unwrap().push(Note { beat: 0., ..source });
    assert_eq!(c.beat + c.notes()[1].beat - c.offset(), 2.);
    c.trim(4., 8., 120.).unwrap();
    assert_eq!(c.beat + c.notes()[0].beat - c.offset(), 5.);
    c.trim(2., 8., 120.).unwrap();
    assert_eq!(c.notes().len(), 2);
    assert_eq!(c.offset(), 0.);
}

#[test]
fn midi_pedal_release_sets_imported_note_length() {
    // One note played for 24 ticks and held by the pedal through tick 96.
    let events = [
        0, 0x90, 60, 99, 12, 0xb0, 64, 127, 12, 0x80, 60, 0, 72, 0xb0, 64, 0, 0, 0xff, 0x2f, 0,
    ];
    let mut file = b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x60MTrk".to_vec();
    file.extend_from_slice(&(events.len() as u32).to_be_bytes());
    file.extend_from_slice(&events);
    let mut project = Project::default();
    let ids = midi::import(&mut project, "Test", &file, 0.).unwrap();
    let notes = project.clip(ids[0]).unwrap().notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].length, 1.);
}

#[test]
fn fractional_frame_splits_keep_overlapping_fades_and_sample_phase() {
    for mut p in [audio(), audio(), midi()]
        .into_iter()
        .enumerate()
        .map(|(index, mut p)| {
            if index == 1 {
                p.tracks[0].clips[0].reverse(p.bpm).unwrap();
            }
            p
        })
    {
        let c = &mut p.tracks[0].clips[0];
        c.fades = [c.length * 0.92, c.length * 0.84];
        let id = c.id;
        let original = render(&p, 32000);
        let right = p.split(id, 0.138828).unwrap();
        let right = p.split(right, 0.98333).unwrap();
        p.split(right, 1.71385).unwrap();
        let after = render(&p, 32000);
        for (i, (a, b)) in after.iter().zip(&original).enumerate() {
            assert_eq!(a, b, "sample {i} on {:?}", p.tracks[0].instrument.voice);
        }
        let mut bytes = vec![];
        write_project(&p, &mut bytes).unwrap();
        let saved = read_project(&mut bytes.as_slice()).unwrap();
        assert_eq!(render(&saved, 32000), original);
    }
}

#[test]
fn midi_exports_join_split_sustains_but_keep_overlapping_unisons() {
    let mut p = midi();
    let c = &mut p.tracks[0].clips[0];
    let id = c.id;
    let unison = c.notes()[0];
    c.notes_mut().unwrap().push(unison);
    let initial = midi::export(&p).unwrap();
    let next = p.split(id, 0.818125).unwrap();
    p.split(next, 1.875).unwrap();
    assert_eq!(midi::export(&p).unwrap(), initial);
    p.clip_mut(next).unwrap().muted = true;
    assert_ne!(midi::export(&p).unwrap(), initial);
}

#[test]
fn print_bakes_inserts_keeps_automation_and_shared_returns_and_undo() {
    let mut p = midi();
    let track = p.tracks[0].id;
    let mut fx = Effect::new(p.id(), FxKind::Drive);
    fx.params[3] = 0.7;
    let t = &mut p.tracks[0];
    t.clips[0].beat = 0.82165;
    t.pan = -0.2;
    t.sends = [0.35, 0.2];
    t.armed = true;
    t.solo = true;
    t.effects.push(fx);
    t.automation[0] = vec![
        Point {
            beat: 0.,
            value: -3.,
        },
        Point {
            beat: 8.,
            value: -15.,
        },
    ];
    let original = render(&p, 40000);
    let mut s = Session::new(p).unwrap();
    let id = s
        .edit("Bounce in place", |p| {
            bounce_track(p, track, 8000, 0.5, Graph::new, |_| true)
        })
        .unwrap();
    let p = s.project();
    let old = &p.tracks[0];
    let new = &p.tracks[1];
    assert!(old.mute && !old.solo && !old.armed);
    assert!(new.is_audio() && new.effects.is_empty() && new.solo);
    assert_eq!(new.clips[0].id, id);
    assert_eq!(new.clips[0].beat, 0.82165);
    assert_eq!(new.sends, old.sends);
    assert_eq!(new.automation, old.automation);
    for (a, b) in render(p, 40000)
        .iter()
        .flatten()
        .zip(original.iter().flatten())
    {
        assert!((a - b).abs() < 0.000002, "{a} {b}");
    }
    assert!(s.undo() && s.project().assets.is_empty());
    assert_eq!(s.project().tracks.len(), 1);
    assert!(s.project().tracks[0].solo && s.project().tracks[0].armed);
    assert!(s.redo() && s.project().assets.len() == 1);
}
#[test]
fn cancelled_print_keeps_the_session_and_original_track_untouched() {
    let mut p = audio();
    let track = p.tracks[0].id;
    let before = serde_json::to_value(&p).unwrap();
    assert!(bounce_track(&mut p, track, 8000, 0., Graph::new, |_| false).is_err());
    assert_eq!(serde_json::to_value(&p).unwrap(), before);
}
