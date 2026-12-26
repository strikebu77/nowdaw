use nowdaw::audio::{MidiEvent, Take, pair};
use nowdaw_engine::{dsp::*, *};

#[test]
fn loop_capture_stops_exactly_on_the_pass_limit_inside_a_callback() {
    let p = Project::default();
    let range = Region {
        start: 0.,
        end: 0.01,
    };
    let rate = 8000;
    let total = p.timeline().frame(range.end, rate) as usize * MAX_PASSES;
    let (mut client, mut rt) = pair(Graph::new(&p, rate).unwrap());
    let (mut send, rx) = rtrb::RingBuffer::new(total + 71);
    for _ in 0..total + 71 {
        send.push([0.25; 2]).unwrap();
    }
    client.input(Some(rx)).unwrap();
    client.loop_takes(0., range).unwrap();
    rt.process(&mut vec![SILENCE; total + 71]);
    let mut recorded = Vec::new();
    client.captured(&mut recorded);
    assert_eq!(recorded.len(), total);
    assert!(recorded.iter().all(|s| *s == [0.25; 2]));
    assert!(!client.playing());
    assert!((client.record_beat() - MAX_PASSES as f64 * range.len()).abs() < 1e-10);
    assert_eq!(client.drops(), 0);
}

#[test]
fn expression_values_are_chased_across_loop_passes() {
    let mut p = Project::default();
    let id = p.add_track("Synth", Voice::Keys);
    p.track_mut(id).unwrap().armed = true;
    let mut take = Take::new(&p, 4.).unwrap();
    take.repeats = Some(Region { start: 4., end: 6. });
    take.control(3.9, Controller::Expression, 90);
    take.midi(4., 62, 100);
    take.control(5., Controller::PitchBend, -525);
    take.control(6.75, Controller::PitchBend, 0);
    take.midi(7., 62, 0);
    take.stop(7.5);
    let mut session = Session::new(p).unwrap();
    take.commit(&mut session, 8000, 0, None).unwrap();
    let passes = &session.project().track(id).unwrap().takes[0].passes;
    assert_eq!(passes.len(), 2);
    let next = passes[1].controllers();
    assert_eq!(next.len(), 3);
    assert_eq!((next[0].beat, next[0].value), (0., -525));
    assert_eq!((next[1].beat, next[1].value), (0., 90));
    assert_eq!((next[2].beat, next[2].value), (0.75, 0));
}

#[test]
fn loop_take_keeps_one_continuous_source_and_chooses_last_complete_pass() {
    let mut p = Project::default();
    p.master_fx.clear();
    let track = p.add_track("Mic", Voice::Audio);
    p.track_mut(track).unwrap().armed = true;
    p.track_mut(track).unwrap().volume_db = 0.;
    let me = p.add_track("Keys", Voice::Keys);
    p.track_mut(me).unwrap().armed = true;
    let range = Region {
        start: 0.25,
        end: 0.5,
    };
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let (mut send, rx) = rtrb::RingBuffer::new(3800);
    for i in 0..3800 {
        send.push(
            [if i < 1000 {
                0.
            } else if i < 2000 {
                0.1
            } else if i < 3000 {
                0.2
            } else {
                0.3
            }; 2],
        )
        .unwrap();
    }
    client.input(Some(rx)).unwrap();
    let mut midi = client.take_midi_input().unwrap();
    let mut take = Take::new(&p, range.start).unwrap();
    take.repeats = Some(range);
    client.loop_takes(0., range).unwrap();
    rt.process(&mut [SILENCE; 1733]);
    midi.push(MidiEvent::parse(&[0x90, 60, 91]).unwrap())
        .unwrap();
    rt.process(&mut [SILENCE; 781]);
    midi.push(MidiEvent::parse(&[0x80, 60, 0]).unwrap())
        .unwrap();
    rt.process(&mut [SILENCE; 1023]);
    while let Some(note) = client.next_midi() {
        assert!(note.recording);
        take.midi(note.beat, note.key, note.velocity);
    }
    assert_eq!(client.beat(), 1537. / 4000.);
    assert_eq!(client.record_beat(), 3537. / 4000.);
    take.stop(client.record_beat());
    take.collect_audio(&mut client, 0);
    assert_eq!(take.frames.len(), 2537);
    let mut session = Session::new(p).unwrap();
    let ids = take.commit(&mut session, 8000, 0, None).unwrap();
    let p = session.project();
    assert_eq!(p.assets.len(), 1);
    let t = p.track(track).unwrap();
    let passes = &t.takes[0].passes;
    assert_eq!(passes.len(), 3);
    assert!((passes[2].length - 537. / 4000.).abs() < 1e-10);
    assert_eq!(p.clip(ids[0]).unwrap().take, Some(passes[1].id));
    let midi = &p.track(me).unwrap().takes[0].passes;
    assert_eq!(midi.len(), 2);
    assert!((midi[0].notes()[0].length - 267. / 4000.).abs() < 1e-10);
    assert!((midi[1].notes()[0].length - 514. / 4000.).abs() < 1e-10);
    let mut isolated = p.clone();
    isolated.isolate(track, true).unwrap();
    let mut out = [SILENCE; 1000];
    Graph::new(&isolated, 8000).unwrap().render(1000, &mut out);
    assert!(out.iter().all(|s| *s == [0.2; 2]));
    assert!(session.undo());
    assert!(session.project().assets.is_empty());
    assert!(
        session
            .project()
            .tracks
            .iter()
            .all(|t| t.takes.is_empty() && t.clips.is_empty())
    );
}

#[test]
fn promote_a_section_preserves_the_rest_and_other_overdubs() {
    let mut p = Project::default();
    p.master_fx.clear();
    let id = p.add_track("Mic", Voice::Audio);
    p.track_mut(id).unwrap().volume_db = 0.;
    let [a, b, c] = [0.125, 0.25, 0.0625]
        .map(|v| p.add_sample(Sample::new("Take".into(), 8000, vec![[v; 2]; 4000]).unwrap()));
    let unrelated = p.add_audio(id, 0., c).unwrap();
    p.add_takes(
        id,
        vec![
            Clip::audio(0, "One".into(), 0., 1., a),
            Clip::audio(0, "Two".into(), 0., 1., b),
        ],
        1,
    )
    .unwrap();
    p.retain_used_audio();
    assert_eq!(p.assets.len(), 3);
    let group = p.track(id).unwrap().takes[0].clone();
    let take = group.passes[0].id;
    let mut s = Session::new(p).unwrap();
    s.edit("Promote", |p| {
        Edit::PromoteTake {
            track: id,
            take,
            range: Some(Region {
                start: 0.25,
                end: 0.75,
            }),
        }
        .apply(p)
    })
    .unwrap();
    assert_eq!(s.project().track(id).unwrap().clips.len(), 4);
    assert!(s.project().clip(unrelated).is_ok());
    let mut out = [SILENCE; 4000];
    let mut bytes = Vec::new();
    write_project(s.project(), &mut bytes).unwrap();
    let mut restored = read_project(bytes.as_slice()).unwrap();
    Graph::new(&restored, 8000).unwrap().render(0, &mut out);
    for (i, s) in out.into_iter().enumerate() {
        let value = if (1000..3000).contains(&i) {
            0.1875
        } else {
            0.3125
        };
        assert_eq!(s, [value; 2]);
    }
    let copy = Edit::DuplicateTrack { track: id }
        .apply(&mut restored)
        .unwrap()
        .unwrap();
    assert_ne!(restored.track(copy).unwrap().takes[0].id, group.id);
    restored.validate().unwrap();
    assert!(s.undo());
    assert_eq!(s.project().track(id).unwrap().clips.len(), 2);
    assert!(s.redo());
    s.edit("Keep comp", |p| p.keep_comp(id, group.id)).unwrap();
    assert!(s.project().track(id).unwrap().takes.is_empty());
    assert!(
        s.project()
            .track(id)
            .unwrap()
            .clips
            .iter()
            .all(|c| c.take.is_none())
    );
    assert!(s.undo());
    assert_eq!(s.project().track(id).unwrap().takes.len(), 1);
}
