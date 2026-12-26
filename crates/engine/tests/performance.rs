use nowdaw_engine::{dsp::*, *};

fn data() -> (Project, Id) {
    let mut p = Project::default();
    p.master_fx.clear();
    let t = p.add_track("Test", Voice::Bass);
    let id = p.id();
    let mut c = Clip::midi(
        id,
        "Held".into(),
        0.,
        4.,
        vec![Note {
            beat: 0.,
            length: 4.,
            key: 69,
            velocity: 120,
        }],
    );
    use Controller::*;
    c.set_controllers(vec![
        ControlChange {
            beat: 1.,
            controller: PitchBend,
            value: 8191,
        },
        ControlChange {
            beat: 2.,
            controller: PitchBend,
            value: 0,
        },
        ControlChange {
            beat: 2.,
            controller: Modulation,
            value: 96,
        },
        ControlChange {
            beat: 2.5,
            controller: Expression,
            value: 0,
        },
        ControlChange {
            beat: 3.,
            controller: Expression,
            value: 127,
        },
        ControlChange {
            beat: 3.,
            controller: Modulation,
            value: 0,
        },
    ])
    .unwrap();
    let track = p.track_mut(t).unwrap();
    track.instrument.tone = 0.;
    track.instrument.detune = 0.;
    track.clips.push(c);
    (p, id)
}

fn render(p: &Project, at: i64, frames: usize, block: usize) -> Vec<Frame> {
    let mut g = Graph::new(p, 8000).unwrap();
    let mut audio = vec![SILENCE; frames];
    for (i, samples) in audio.chunks_mut(block).enumerate() {
        g.render(at + (block * i) as i64, samples);
    }
    audio
}

#[test]
fn bends_reach_two_semitones_and_keep_phase_across_seek_split_and_consolidate() {
    let (mut p, id) = data();
    let audio = render(&p, 0, 16000, 256);
    let crossings = |data: &[Frame]| {
        data.windows(2)
            .filter(|s| s[0][0] <= 0. && s[1][0] > 0.)
            .count()
    };
    assert!((219..=221).contains(&crossings(&audio[..4000])));
    assert!((246..=248).contains(&crossings(&audio[4000..8000])));
    assert!(audio[10000..12000].iter().all(|s| *s == SILENCE));
    assert_eq!(render(&p, 4771, 5400, 51), audio[4771..10171]);
    let cut = p.split(id, 1.5).unwrap();
    assert_eq!(audio, render(&p, 0, 16000, 113));
    let joined = consolidate(&mut p, &[id, cut], 8000, |_| true).unwrap();
    assert_eq!(p.clip(joined[0]).unwrap().controllers().len(), 6);
    assert_eq!(audio, render(&p, 0, 16000, 79));
}

#[test]
fn controllers_roundtrip_in_project_and_midi_and_reject_bad_edits() {
    let (p, id) = data();
    let events = p.clip(id).unwrap().controllers().to_vec();
    let midi = midi::export(&p).unwrap();
    let mut imported = Project::default();
    let ids = midi::import(&mut imported, "sample.mid", &midi, 0.).unwrap();
    assert_eq!(imported.clip(ids[0]).unwrap().controllers(), events);
    let mut bytes = Vec::new();
    write_project(&p, &mut bytes).unwrap();
    let mut session = Session::new(read_project(&bytes[..]).unwrap()).unwrap();
    assert_eq!(session.project().clip(id).unwrap().controllers(), events);
    for (controller, value) in [
        (Controller::PitchBend, 8192),
        (Controller::Modulation, 128),
        (Controller::Expression, -1),
    ] {
        assert!(
            session
                .edit("Wrong value", |p| Edit::MidiControllers {
                    clip: id,
                    events: vec![ControlChange {
                        beat: 0.,
                        controller,
                        value
                    }]
                }
                .apply(p))
                .is_err()
        );
    }
    assert_eq!(session.revision(), 0);
    session
        .edit("Clear", |p| {
            Edit::MidiControllers {
                clip: id,
                events: vec![],
            }
            .apply(p)
        })
        .unwrap();
    assert!(session.project().clip(id).unwrap().controllers().is_empty());
    assert!(session.undo());
    assert_eq!(session.project().clip(id).unwrap().controllers(), events);
}
