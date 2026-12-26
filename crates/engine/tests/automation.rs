use nowdaw_engine::{dsp::*, *};
use serde_json::json;

fn session() -> (Project, Id, Id) {
    let mut p = Project::default();
    let t = p.add_track("Test", Voice::Audio);
    let sample = Sample::new("source".into(), 8000, vec![[0.12, -0.26]; 8000]).unwrap();
    let sample = p.add_sample(sample);
    p.add_audio(t, 0., sample).unwrap();
    let id = p.id();
    let mut fx = Effect::new(id, FxKind::Drive);
    fx.params = [0.35, 0.5, 0.75, 1.];
    let track = p.track_mut(t).unwrap();
    track.volume_db = 0.;
    track.effects.push(fx);
    p.master_fx.clear();
    (p, t, id)
}
fn render(p: &Project, step: usize) -> Vec<Frame> {
    let mut g = Graph::new(p, 8000).unwrap();
    let mut frames = vec![SILENCE; 8000];
    for (i, s) in frames.chunks_mut(step).enumerate() {
        g.render((i * step) as i64, s);
    }
    frames
}
#[test]
fn wet_mix_is_sample_accurate_and_independent_of_callback_size() {
    let (mut p, t, id) = session();
    let wet = render(&p, 127);
    let control = ControlId::Knob(3);
    let fx = p.effect_mut(t, id).unwrap();
    *fx.curve_mut(control).unwrap() = vec![
        Point {
            beat: 0.,
            value: 0.,
        },
        Point {
            beat: 1.,
            value: 1.,
        },
    ];
    assert_eq!(fx.control_value(control, 0.75).unwrap(), 0.75);
    let long = render(&p, 256);
    let short = render(&p, 37);
    assert_eq!(long, short);
    for (i, s) in long.iter().enumerate() {
        let w = (i as f32 / 4000.).min(1.);
        for (k, dry) in [0.12, -0.26].into_iter().enumerate() {
            assert!((s[k] - (dry + (wet[i][k] - dry) * w)).abs() < 0.000001);
        }
    }
    p.effect_mut(t, id).unwrap().enabled = false;
    assert!(render(&p, 43).iter().all(|s| *s == [0.12, -0.26]));
}

#[test]
fn insert_automation_is_transactional_and_follows_identity() {
    let (p, t, id) = session();
    let mut s = Session::new(p).unwrap();
    let command = |params| serde_json::from_value::<Batch>(params).unwrap();
    let automation = json!({"op":"effect_automation","track":t,"effect":id,"control":{"knob":0},"points":[{"beat":0.0,"value":0.2},{"beat":4.0,"value":0.8}]});
    s.apply(&command(json!({"ops":[automation,{"op":"add_effect","track":t,"kind":"filter"},{"op":"move_effect","track":t,"effect":id,"index":1}]}))).unwrap();
    let p = s.project();
    let fx = &p.track(t).unwrap().effects[1];
    let curve = fx.curve(ControlId::Knob(0)).unwrap();
    assert_eq!(curve.len(), 2);
    assert_eq!(fx.value_at(0, 2.), 0.5);
    let mut bytes = vec![];
    write_project(p, &mut bytes).unwrap();
    let q = read_project(&bytes[..]).unwrap();
    assert_eq!(
        q.effect(t, id).unwrap().curve(ControlId::Knob(0)).unwrap(),
        curve
    );
    assert!(s.undo());
    for (field, v) in [
        ("points", json!([{"beat":0,"value":-0.01}])),
        (
            "points",
            json!([{"beat":1,"value":0.1},{"beat":1,"value":0.2}]),
        ),
        ("control", json!({"knob":4})),
        ("control", json!({"plugin":0})),
    ] {
        let mut bad = automation.clone();
        bad[field] = v;
        assert!(s.apply(&command(json!({"ops":[automation,bad]}))).is_err());
        assert!(!s.project().effect(t, id).unwrap().curves_active());
    }
}

#[test]
fn native_controls_respect_stepping_and_automation_capability() {
    let mut p = Parameter {
        id: 1,
        name: "step".into(),
        min: -8.,
        max: 8.,
        stepped: true,
        default_value: Some(1.),
        value: 2.,
        automatable: true,
        automation: Default::default(),
    };
    assert_eq!(p.at(0.), 2.);
    p.automation = vec![
        Point {
            beat: 0.,
            value: 0.,
        },
        Point {
            beat: 1.,
            value: 1.,
        },
    ]
    .into();
    assert_eq!(p.at(0.52), 0.);
    assert_eq!(p.at(0.6), 2.);
    assert_eq!(p.normalized(2.), 0.625);
    let mut project = Project::default();
    let mut fx = Effect::new(project.id(), FxKind::Clap);
    fx.external = Some(Box::new(External {
        path: "test.clap".into(),
        identifier: "test".into(),
        name: "fixture".into(),
        instrument: false,
        params: vec![p],
        state: None,
    }));
    project.master_fx.push(fx);
    project.validate().unwrap();
    project.master_fx[1].external.as_mut().unwrap().params[0].automatable = false;
    assert!(project.validate().is_err());
}
