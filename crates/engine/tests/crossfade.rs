use nowdaw_engine::{dsp::*, *};

fn project() -> (Project, Id) {
    let mut p = Project::default();
    p.master_fx.clear();
    let t = p.add_track("Mic", Voice::Audio);
    p.track_mut(t).unwrap().volume_db = 0.;
    (p, t)
}
fn render(p: &Project, n: usize) -> Vec<Frame> {
    let mut g = Graph::new(p, 8000).unwrap();
    let mut data = vec![SILENCE; n];
    for (i, buf) in data.chunks_mut(97).enumerate() {
        g.render((i * 97) as i64, buf);
    }
    data
}

#[test]
fn complementary_equal_power_across_a_tempo_change_and_inside_a_split() {
    let (mut p, t) = project();
    p.set_tempo(
        119.3,
        vec![TempoPoint {
            beat: 1.55,
            bpm: 89.,
        }]
        .try_into()
        .unwrap(),
    )
    .unwrap();
    let a = p.add_sample(Sample::new("Left".into(), 8000, vec![[1., 0.]; 8000]).unwrap());
    let b = p.add_sample(Sample::new("Right".into(), 8000, vec![[0., 1.]; 8000]).unwrap());
    let left = p.add_audio(t, 0., a).unwrap();
    let right = p.add_audio(t, 1.321, b).unwrap();
    let start = p.timeline().frame(1.321, 8000) as usize;
    p.crossfade(&[right, left], 10., None).unwrap();
    assert_eq!(p.clip(left).unwrap().fade_curves[1], FadeCurve::EqualPower);
    let out = render(&p, 9000);
    assert_eq!(out[start], [1., 0.]);
    assert_eq!(out[7999], [0., 1.]);
    for (i, [l, r]) in out.iter().copied().enumerate() {
        assert!((l * l + r * r - 1.).abs() < 1e-6, "{i} {l} {r}");
    }
    p.split(left, 1.633).unwrap();
    p.split(right, 1.555).unwrap();
    let mut bytes = Vec::new();
    write_project(&p, &mut bytes).unwrap();
    let restored = read_project(&bytes[..]).unwrap();
    assert_eq!(render(&restored, 9000), out);
}

#[test]
fn auto_join_preserves_a_continuous_recording_in_either_direction() {
    for reversed in [false, true] {
        let (mut p, t) = project();
        let data = (0..24000).map(|i| [(i as f32 * 0.41).sin(); 2]).collect();
        let a = p.add_sample(Sample::new("Mic".into(), 8000, data).unwrap());
        let left = p.add_audio(t, 0., a).unwrap();
        if reversed {
            let (time, c) = p.timed_clip(left).unwrap();
            c.reverse(time).unwrap();
        }
        let before = render(&p, 24000);
        let middle = p.split(left, 1.335).unwrap();
        let right = p.split(middle, 3.717).unwrap();
        let mut s = Session::new(p).unwrap();
        s.edit("Join", |p| {
            Edit::Crossfade {
                clips: vec![middle, right, left],
                milliseconds: Some(13.),
                curve: None,
            }
            .apply(p)
        })
        .unwrap();
        let p = s.project();
        assert_eq!(p.assets.len(), 1);
        let c = p.clip(middle).unwrap();
        assert_eq!(c.fade_curves, [FadeCurve::Linear; 2]);
        assert!((c.fades[0] - 0.026).abs() < 1e-8);
        let after = render(p, 24000);
        for (i, (a, b)) in after.iter().zip(before).enumerate() {
            assert!((a[0] - b[0]).abs() < 1e-5, "frame {i} {a:?} {b:?}");
        }
        assert!(s.undo());
        assert_eq!(s.project().clip(middle).unwrap().fades, [0.; 2]);
    }
}

#[test]
fn handle_limits_and_insufficient_overlaps_are_atomic() {
    let (mut p, t) = project();
    let a = p.add_sample(Sample::new("Mic".into(), 8000, vec![[0.1; 2]; 4000]).unwrap());
    let left = p.add_audio(t, 0., a).unwrap();
    let right = p.add_audio(t, 1., a).unwrap();
    assert!(p.crossfade(&[left, right], 10., None).is_err());
    p.clip_mut(left).unwrap().length = 0.995;
    p.clip_mut(right).unwrap().beat = 0.995;
    let third = p.add_audio(t, 4., a).unwrap();
    assert!(p.crossfade(&[left, right, third], 50., None).is_err());
    assert_eq!(p.clip(left).unwrap().length, 0.995);
    assert_eq!(p.clip(left).unwrap().fades, [0.; 2]);
    p.crossfade(&[left, right], 50., None).unwrap();
    assert!((p.clip(left).unwrap().end() - 1.).abs() < 1e-9);
    assert!((p.clip(left).unwrap().fades[1] - 0.005).abs() < 1e-9);
    assert_eq!(p.clip(right).unwrap().beat, 0.995);
    assert!(p.crossfade(&[left, right], f64::NAN, None).is_err());
}
