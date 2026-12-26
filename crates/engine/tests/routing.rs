use nowdaw_engine::{dsp::*, *};

fn sources() -> (Project, [Id; 3]) {
    let mut p = Project::default();
    p.master_fx.clear();
    let ids = [0.0625, 0.125, 0.25].map(|v| {
        let id = p.add_track("Signal", Voice::Audio);
        let sample = p.add_sample(Sample::new("DC".into(), 8000, vec![[v; 2]; 2048]).unwrap());
        p.add_audio(id, 0., sample).unwrap();
        p.track_mut(id).unwrap().volume_db = 0.;
        id
    });
    (p, ids)
}
fn render(p: &Project) -> Vec<Frame> {
    let mut g = Graph::new(p, 8000).unwrap();
    let mut out = vec![SILENCE; 2048];
    for (i, s) in out.chunks_mut(137).enumerate() {
        g.render((i * 137) as i64, s);
    }
    out
}
fn compress(p: &mut Project, track: Id, source: Id) -> Id {
    let mut fx = Effect::new(p.id(), FxKind::Compressor);
    fx.params = [0.5, 1., 0., 1.];
    let id = fx.id;
    p.fx_mut(track).unwrap().push(fx);
    Edit::Sidechain {
        track,
        effect: id,
        source: Some(source),
    }
    .apply(p)
    .unwrap();
    id
}

#[test]
fn muted_bus_detector_follows_its_children_and_stays_out_of_the_mix_and_sends() {
    let (mut p, [target, b, c]) = sources();
    let bus = p.group(&[b, c], "Key bus").unwrap();
    let compressor = compress(&mut p, target, bus);
    p.track_mut(bus).unwrap().mute = true;
    for id in [bus, b, c] {
        p.track_mut(id).unwrap().sends = [1., 1.];
    }
    let mix = render(&p);
    assert_eq!(mix[0], [0.0625; 2]);
    assert!(mix[1800][0] < 0.015);
    assert!(mix.iter().all(|s| s[0] == s[1] && s[0] <= 0.0625));
    p.track_mut(bus).unwrap().mute = false;
    p.track_mut(bus).unwrap().volume_db = -90.;
    p.track_mut(target).unwrap().solo = true;
    p.tracks.reverse();
    assert_eq!(mix, render(&p));
    let mut stem = p.clone();
    stem.isolate(target, true).unwrap();
    assert_eq!(mix, render(&stem));
    p.track_mut(c).unwrap().mute = true;
    let less = render(&p);
    assert!(less[1800][0] > mix[1800][0] * 2.);
    p.effect_mut(target, compressor).unwrap().enabled = false;
    assert!(render(&p).iter().all(|s| *s == [0.0625; 2]));
}

#[test]
fn compressor_feedback_is_rejected_across_buses_and_removal_restores_internal_input() {
    let (mut p, [a, b, c]) = sources();
    let group = p.group(&[b], "Key bus").unwrap();
    let fx = compress(&mut p, a, group);
    let master = compress(&mut p, 0, group);
    assert!(!p.can_route(a, group));
    assert!(p.route(a, group).is_err());
    assert!(!p.can_sidechain(b, a));
    assert!(!p.can_sidechain(a, a));
    assert!(p.can_sidechain(c, a));
    let mut bad = Effect::new(p.id(), FxKind::Compressor);
    bad.sidechain = Some(a);
    p.track_mut(b).unwrap().effects.push(bad);
    assert!(p.validate().is_err());
    p.track_mut(b).unwrap().effects.clear();
    p.validate().unwrap();
    let mut bytes = Vec::new();
    write_project(&p, &mut bytes).unwrap();
    let mut copy = read_project(bytes.as_slice()).unwrap();
    assert_eq!(copy.effect(a, fx).unwrap().sidechain, Some(group));
    copy.remove_track(group).unwrap();
    copy.validate().unwrap();
    assert_eq!(copy.effect(a, fx).unwrap().sidechain, None);
    assert_eq!(copy.effect(0, master).unwrap().sidechain, None);
    let mut s = Session::new(p).unwrap();
    s.edit("Reset", |p| {
        Edit::ResetEffect {
            track: a,
            effect: fx,
        }
        .apply(p)
    })
    .unwrap();
    assert_eq!(s.project().effect(a, fx).unwrap().sidechain, None);
    assert!(s.undo());
    assert_eq!(s.project().effect(a, fx).unwrap().sidechain, Some(group));
}

#[test]
fn isolated_track_uses_a_sibling_as_key_without_adding_its_audio() {
    let (mut p, [a, b, c]) = sources();
    let bus = p.group(&[a, b], "All").unwrap();
    compress(&mut p, a, b);
    compress(&mut p, bus, c);
    compress(&mut p, 0, c);
    p.track_mut(b).unwrap().pan = 1.;
    p.track_mut(a).unwrap().solo = true;
    let solo = render(&p);
    p.isolate(a, true).unwrap();
    assert_eq!(solo, render(&p));
    assert!(solo.iter().all(|s| s[0] == s[1] && s[0] <= 0.0625));
    assert!(solo[1800][0] < 0.004);
}
#[test]
fn joining_the_program_never_prints_a_detector_earlier_in_the_project() {
    let (mut p, [key, target, _]) = sources();
    let fx = compress(&mut p, target, key);
    let id = p.track(target).unwrap().clips[0].id;
    let after = p.split(id, 0.25).unwrap();
    let ids = consolidate(&mut p, &[id, after], 8000, |_| true).unwrap();
    assert_eq!(ids.len(), 1);
    let Content::Audio { asset, .. } = p.clip(ids[0]).unwrap().content else {
        panic!()
    };
    assert!(p.assets[&asset].frames.iter().all(|s| *s == [0.125; 2]));
    assert_eq!(p.effect(target, fx).unwrap().sidechain, Some(key));
    p.validate().unwrap();
}

#[test]
fn nested_summing_solo_mute_and_reordering() {
    let (mut p, [a, b, c]) = sources();
    let flat = render(&p);
    let g = p.group(&[a, b], "Pair").unwrap();
    let h = p.group(&[g, c], "All").unwrap();
    assert_eq!(render(&p), flat);
    p.tracks.reverse();
    assert_eq!(render(&p), flat);
    p.track_mut(g).unwrap().solo = true;
    assert!(render(&p).iter().all(|s| *s == [0.1875; 2]));
    p.track_mut(g).unwrap().solo = false;
    p.track_mut(b).unwrap().solo = true;
    assert_eq!(render(&p)[0], [0.125; 2]);
    p.track_mut(h).unwrap().mute = true;
    assert!(render(&p).iter().all(|s| *s == SILENCE));
    p.track_mut(h).unwrap().mute = false;
    p.track_mut(b).unwrap().solo = false;
    p.track_mut(g).unwrap().pan = 1.;
    p.track_mut(h).unwrap().volume_db = -6.;
    assert_eq!(render(&p)[0], [0.25 * db(-6.), 0.4375 * db(-6.)]);
}
#[test]
fn route_is_transactional_rejects_cycles_and_removing_a_bus_reconnects_its_inputs() {
    let (mut p, [a, b, c]) = sources();
    let g = p.group(&[a, b], "Pair").unwrap();
    let h = p.group(&[g, c], "All").unwrap();
    assert!(!p.can_route(g, g));
    assert!(!p.can_route(h, a));
    assert!(!p.can_route(h, g));
    assert!(p.can_route(c, g));
    let mut session = Session::new(p).unwrap();
    let rev = session.revision();
    for edit in [
        Edit::Route {
            track: h,
            output: g,
        },
        Edit::Route {
            track: c,
            output: a,
        },
        Edit::Route {
            track: a,
            output: 999,
        },
        Edit::Group {
            tracks: vec![a, c],
            name: "mixed".into(),
        },
        Edit::Group {
            tracks: vec![a, a],
            name: "duplicate".into(),
        },
    ] {
        assert!(session.edit("invalid", |p| edit.apply(p)).is_err());
    }
    assert!(
        session
            .edit("arm bus", |p| {
                p.track_mut(g)?.armed = true;
                Ok(())
            })
            .is_err()
    );
    assert!(
        session
            .edit("cycle", |p| {
                p.track_mut(h)?.output = g;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(session.revision(), rev);
    session
        .edit("remove", |p| Edit::DeleteTrack { track: g }.apply(p))
        .unwrap();
    for id in [a, b, c] {
        assert_eq!(session.project().track(id).unwrap().output, h);
    }
    assert!(session.undo());
    assert_eq!(session.project().track(a).unwrap().output, g);
    let mut bytes = Vec::new();
    write_project(session.project(), &mut bytes).unwrap();
    let restored = read_project(bytes.as_slice()).unwrap();
    assert_eq!(restored.track(g).unwrap().output, h);
    assert_eq!(render(&restored), render(session.project()));
}
#[test]
fn track_stem_keeps_ancestors_and_group_stem_keeps_members() {
    let (mut p, [a, b, c]) = sources();
    let g = p.group(&[a, b], "Pair").unwrap();
    let h = p.group(&[g, c], "All").unwrap();
    p.track_mut(h).unwrap().volume_db = -3.;
    p.track_mut(g).unwrap().pan = 1.;
    p.track_mut(g).unwrap().mute = true;
    p.track_mut(c).unwrap().solo = true;
    let mut stem = p.clone();
    stem.isolate(a, true).unwrap();
    assert_eq!(stem.tracks.len(), 3);
    assert_eq!(render(&stem)[0], [0., 0.0625 * db(-3.)]);
    p.isolate(g, true).unwrap();
    assert_eq!(p.tracks.len(), 4);
    assert_eq!(render(&p)[0], [0., 0.1875 * db(-3.)]);
}
#[test]
fn printing_member_or_bus_rejoins_parent_and_does_not_double_its_gain() {
    for member in [false, true] {
        let (mut p, [a, b, c]) = sources();
        let g = p.group(&[a, b], "Pair").unwrap();
        let h = p.group(&[g, c], "All").unwrap();
        p.track_mut(g).unwrap().volume_db = -6.;
        p.track_mut(h).unwrap().pan = 0.5;
        let f = Effect::new(p.id(), FxKind::Drive);
        p.track_mut(g).unwrap().effects.push(f);
        let before = render(&p);
        let id = if member { a } else { g };
        let clip = bounce_track(&mut p, id, 8000, 0., Graph::new, |_| true).unwrap();
        let printed = p.track(p.owner(clip).unwrap()).unwrap();
        assert_eq!(printed.output, if member { g } else { h });
        assert_eq!(render(&p), before);
    }
}
