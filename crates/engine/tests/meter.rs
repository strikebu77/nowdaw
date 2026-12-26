use nowdaw_engine::{dsp::Graph, *};

fn change(beat: f64, beats: u8, unit: u8) -> MeterPoint {
    MeterPoint {
        beat,
        meter: Meter { beats, unit },
    }
}
fn changes() -> Vec<MeterPoint> {
    vec![change(1.25, 3, 4), change(7.25, 7, 8), change(14.25, 5, 4)]
}

#[test]
fn pickups_and_fractional_bar_numbers_are_bidirectional() {
    let map = MeterMap::try_from(changes()).unwrap();
    let bars = map.bars(Meter::default());
    for (number, beat) in [
        (0., -4.),
        (1., 0.),
        (1.5, 0.625),
        (2., 1.25),
        (3., 4.25),
        (4., 7.25),
        (4.5, 9.),
        (5., 10.75),
        (6., 14.25),
        (7., 19.25),
    ] {
        assert_eq!(bars.beat(number), beat);
        assert_eq!(bars.number(beat), number);
    }
    for tick in -960..24000 {
        let beat = tick as f64 / 960.;
        assert!((beat - bars.beat(bars.number(beat))).abs() < 1e-10);
    }
    assert_eq!(bars.position(7.25), (4, 1, 0));
    assert_eq!(bars.position(8.), (4, 2, 480));
    assert_eq!(bars.snap(0.7), 1.25);
    assert_eq!(bars.snap(1.2), 1.25);
    assert_eq!(bars.snap(8.), 7.25);
    assert_eq!(bars.snap(9.), 10.75);
    assert_eq!(
        bars.sections(1.25, 14.25)
            .map(|s| s.start)
            .collect::<Vec<_>>(),
        [1.25, 7.25]
    );
    assert_eq!(bars.sections(11., 11.).count(), 0);
    assert_eq!(
        map.bars(Meter { beats: 1, unit: 4 }).position(7.25),
        (5, 1, 0)
    );
}

#[test]
fn meter_edit_validates_is_undoable_and_roundtrips_with_midi() {
    let mut p = Project::default();
    let t = p.add_track("Keys", Voice::Keys);
    let id = p.id();
    let notes = vec![Note {
        beat: 19.,
        length: 1.,
        key: 64,
        velocity: 97,
    }];
    p.track_mut(t)
        .unwrap()
        .clips
        .push(Clip::midi(id, "Lead".into(), 0., 20., notes.clone()));
    let mut session = Session::new(p).unwrap();
    let edit = |changes| Edit::MeterMap {
        meter: Meter { beats: 5, unit: 8 },
        changes,
    };
    for bad in [
        vec![change(0., 3, 8)],
        vec![change(1., 0, 8)],
        vec![change(1., 3, 9)],
        vec![change(4., 3, 8), change(3., 4, 4)],
        vec![change(2., 2, 4), change(2., 5, 4)],
        vec![change(f64::NAN, 3, 8)],
    ] {
        assert!(session.edit("Invalid", |p| edit(bad).apply(p)).is_err());
        assert_eq!(session.project().meter, Meter::default());
    }
    session
        .edit("Signatures", |p| edit(changes()).apply(p))
        .unwrap();
    assert!(session.undo());
    assert!(session.project().meter_changes.is_empty());
    assert!(session.redo());
    let p = session.project();
    let bytes = midi::export(p).unwrap();
    let mut q = Project::default();
    midi::import(&mut q, "Meter.mid", &bytes, 0.).unwrap();
    assert_eq!(p.meter, q.meter);
    assert_eq!(q.meter_changes, p.meter_changes);
    assert_eq!(q.tracks[0].clips[0].notes(), notes);
    assert_eq!(q.tracks[0].clips[0].end(), 24.25);
}

#[test]
fn click_and_host_downbeats_use_the_nearest_sample() {
    let mut p = Project::default();
    p.set_tempo(
        137.,
        vec![TempoPoint {
            beat: 2.71,
            bpm: 105.,
        }]
        .try_into()
        .unwrap(),
    )
    .unwrap();
    p.meter_changes = changes().try_into().unwrap();
    let rate = 44100;
    let timeline = p.timeline();
    let graph = Graph::new(&p, rate).unwrap();
    for index in -1..100 {
        let measure = p.bars().by_index(index);
        let frame = timeline.frame(measure.start, rate);
        assert_eq!(
            graph.time(frame, 0, true).downbeat(),
            (measure.start, index)
        );
        assert_eq!(graph.time(frame - 1, 0, true).downbeat().1, index - 1);
        let (from, next, accent) = p.bars().click(timeline, frame, rate);
        assert!(accent);
        assert_eq!(from, frame);
        assert_eq!(
            next,
            timeline.frame(
                (measure.start + measure.meter.pulse()).min(measure.end),
                rate
            )
        );
        assert_eq!(p.bars().click(timeline, frame - 1, rate).1, frame);
    }
}
