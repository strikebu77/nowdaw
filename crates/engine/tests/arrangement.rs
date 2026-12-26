use SectionAction::*;
use nowdaw_engine::{
    dsp::{Graph, SILENCE},
    *,
};
use serde_json::json;
use std::sync::Arc;

fn source() -> Project {
    let mut p = Project::default();
    p.master_fx.clear();
    p.set_tempo(
        120.,
        vec![
            TempoPoint { beat: 2., bpm: 60. },
            TempoPoint {
                beat: 4.,
                bpm: 150.,
            },
            TempoPoint {
                beat: 6.,
                bpm: 120.,
            },
        ]
        .try_into()
        .unwrap(),
    )
    .unwrap();
    p.meter_changes = vec![
        MeterPoint {
            beat: 2.,
            meter: Meter { beats: 3, unit: 4 },
        },
        MeterPoint {
            beat: 5.,
            meter: Meter { beats: 5, unit: 8 },
        },
    ]
    .try_into()
    .unwrap();
    p.markers = [0., 1., 2., 5., 6.]
        .into_iter()
        .map(|beat| Marker {
            beat,
            name: format!("{beat}"),
        })
        .collect();
    let t = p.add_track("Reverse", Voice::Audio);
    p.track_mut(t).unwrap().volume_db = 0.;
    let frames = (0..38400)
        .map(|i| [((i as f32) * 0.13).sin() * 0.32; 2])
        .collect();
    let id = p.add_sample(Sample::new("One".into(), 8000, frames).unwrap());
    let clip = p.add_audio(t, 0., id).unwrap();
    let (timeline, c) = p.timed_clip(clip).unwrap();
    c.reverse(timeline).unwrap();
    c.set_fade(0, 3.);
    c.set_fade(1, 4.);
    c.fade_curves = [FadeCurve::EqualPower, FadeCurve::Linear];
    p
}

fn render(p: &Project) -> Vec<Frame> {
    let mut graph = Graph::new(p, 8000).unwrap();
    let mut data = vec![SILENCE; p.timeline().frame(p.end(), 8000) as usize];
    for (i, c) in data.chunks_mut(91).enumerate() {
        graph.render((i * 91) as i64, c);
    }
    data
}

fn close(a: &[Frame], b: &[Frame]) {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert!(
            (x[0] - y[0]).abs() < 2e-6 && (x[1] - y[1]).abs() < 2e-6,
            "{i}: {x:?} vs {y:?}"
        );
    }
}
const RANGE: Region = Region { start: 1., end: 5. };

#[test]
fn edits_keep_reversed_samples_and_fade_slopes_across_tempo_changes() {
    let p = source();
    let pcm = render(&p);
    let at = 4000;
    let end = 27200;
    for op in [Repeat, Insert, Delete] {
        let mut q = p.clone();
        q.arrange(RANGE, op).unwrap();
        let data = render(&q);
        assert!(Arc::ptr_eq(
            &p.assets.values().next().unwrap().frames,
            &q.assets.values().next().unwrap().frames
        ));
        match op {
            Repeat => {
                assert_eq!(q.cycle, Region { start: 5., end: 9. });
                close(&pcm[..end], &data[..end]);
                close(&pcm[at..], &data[end..]);
                assert_eq!(q.bars().at(5.).meter, Meter::default());
                assert_eq!(q.bars().at(6.).meter, Meter { beats: 3, unit: 4 });
                assert_eq!(q.bars().at(9.).meter, Meter { beats: 5, unit: 8 });
                assert_eq!(
                    q.markers.iter().map(|m| m.beat).collect::<Vec<_>>(),
                    [0., 1., 2., 5., 6., 9., 10.]
                );
            }
            Insert => {
                close(&pcm[..at], &data[..at]);
                assert!(data[at..at + 16000].iter().all(|s| *s == SILENCE));
                close(&pcm[at..], &data[at + 16000..]);
                assert_eq!(
                    q.markers.iter().map(|m| m.beat).collect::<Vec<_>>(),
                    [0., 5., 6., 9., 10.]
                );
            }
            Delete => {
                close(&pcm[..at], &data[..at]);
                close(&pcm[end..], &data[at..]);
                assert_eq!(
                    q.markers.iter().map(|m| m.beat).collect::<Vec<_>>(),
                    [0., 1., 2.]
                );
            }
        }
    }
}

#[test]
fn automation_cuts_hold_the_previous_ramp_and_chase_the_next_value() {
    let mut p = source();
    let curve = vec![
        Point {
            beat: 0.,
            value: 0.2,
        },
        Point {
            beat: 4.,
            value: 0.9,
        },
        Point {
            beat: 7.,
            value: 0.3,
        },
    ];
    p.tracks[0].automation[1] = curve.clone();
    let mut fx = Effect::new(p.id(), FxKind::Filter);
    fx.automation[2] = Arc::new(curve.clone());
    p.tracks[0].effects.push(fx);
    let mut master = Effect::new(p.id(), FxKind::Limiter);
    master.automation[1] = Arc::new(curve.clone());
    p.master_fx.push(master);
    for action in [Repeat, Insert, Delete] {
        let mut q = p.clone();
        q.arrange(RANGE, action).unwrap();
        for i in 0..1100 {
            let at = i as f64 / 100.;
            let old = match action {
                Repeat if at >= 5. => at - 4.,
                Insert if at >= 1. => (at - 4.).max(1.),
                Delete if at >= 1. => at + 4.,
                _ => at,
            };
            let expected = envelope(&curve, old, 0.);
            let track = &q.tracks[0];
            for v in [
                track.value(Lane::Pan, at),
                track.effects[0].value_at(2, at),
                q.master_fx[0].value_at(1, at),
            ] {
                assert!(
                    (v - expected).abs() < 2e-6,
                    "{action:?} at {at}: {v} vs {expected}"
                );
            }
        }
        let mut bytes = vec![];
        write_project(&q, &mut bytes).unwrap();
        let r = read_project(&bytes[..]).unwrap();
        assert_eq!(r.tracks[0].automation, q.tracks[0].automation);
    }
}

#[test]
fn take_fragments_can_be_comped_independently_and_original_links_survive_undo() {
    let mut p = Project::default();
    let track = p.add_track("Piano", Voice::Keys);
    let passes = [60, 64]
        .into_iter()
        .map(|key| {
            Clip::midi(
                0,
                format!("Pass {key}"),
                0.,
                8.,
                vec![Note {
                    beat: 0.,
                    length: 8.,
                    key,
                    velocity: 85,
                }],
            )
        })
        .collect();
    p.add_takes(track, passes, 0).unwrap();
    let original = project_header(&p).unwrap();
    let mut session = Session::new(p).unwrap();
    let batch = json!({"ops":[{"op":"arrange","range":{"start":1,"end":5},"action":"repeat"}]});
    session
        .apply_json(serde_json::from_value(batch).unwrap())
        .unwrap();
    let t = session.project().track(track).unwrap();
    assert_eq!(t.takes.len(), 3);
    assert_eq!(t.clips.len(), 3);
    for (clip, set) in t.clips.iter().zip(t.takes.iter()) {
        assert_eq!(clip.take, Some(set.passes[0].id));
        assert_eq!(clip.offset(), set.passes[0].offset());
    }
    let take = t.takes[1].passes[1].id;
    session
        .edit("Comp", |p| p.promote_take(track, take, None))
        .unwrap();
    let clips = &session.project().track(track).unwrap().clips;
    assert_eq!(clips.len(), 3);
    for clip in clips {
        assert_eq!(clip.notes()[0].key, if clip.beat == 5. { 64 } else { 60 });
    }
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(project_header(session.project()).unwrap(), original);
}

#[test]
fn zero_origin_rebases_clock_and_invalid_edits_leave_sources_intact() {
    let mut p = source();
    let pcm = render(&p);
    p.arrange(Region { start: 0., end: 3. }, Delete).unwrap();
    assert_eq!(p.bpm, 60.);
    assert_eq!(p.meter, Meter { beats: 3, unit: 4 });
    close(&render(&p), &pcm[16000..]);
    let original = project_header(&p).unwrap();
    for range in [
        Region {
            start: MAX_BEAT - 4.,
            end: MAX_BEAT,
        },
        Region { start: 2., end: 0. },
        Region {
            start: 0.,
            end: 1. / 10000.,
        },
    ] {
        assert!(p.arrange(range, Repeat).is_err());
        assert_eq!(project_header(&p).unwrap(), original);
    }
}

#[test]
fn recorded_tails_shorter_than_a_midi_tick_survive_on_the_right_of_a_cut() {
    let mut p = Project::default();
    let t = p.add_track("Mic", Voice::Audio);
    p.master_fx.clear();
    let mut frames = vec![SILENCE; 4002];
    frames[4000] = [0.49, -0.23];
    frames[4001] = [0.15, 0.12];
    let asset = p.add_sample(Sample::new("Take".into(), 8000, frames).unwrap());
    p.add_audio(t, 0., asset).unwrap();
    let expected = render(&p);
    p.arrange(Region { start: 0., end: 1. }, Repeat).unwrap();
    let data = render(&p);
    assert_eq!(data.len(), 8002);
    assert_eq!(data[8000..], expected[4000..]);
    assert!(p.track(t).unwrap().clips.last().unwrap().length < MIN_BEAT);
    p.set_bpm(60.).unwrap();
    assert_eq!(p.timeline().frame(p.end(), 8000), 16002);
    let mut starter = starter();
    let range = starter.cycle;
    starter.arrange(range, Repeat).unwrap();
    assert_eq!(starter.markers.len(), 7);
}
