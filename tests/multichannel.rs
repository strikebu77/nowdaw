use nowdaw::audio::{Flags, Take, pair};
use nowdaw_engine::{dsp::*, *};

fn project(routes: &[(u8, Channels)]) -> Project {
    let mut p = Project::default();
    p.master_fx.clear();
    for (pair, mode) in routes {
        let id = p.add_track("Mic", Voice::Audio);
        let t = p.track_mut(id).unwrap();
        t.armed = true;
        t.volume_db = 0.;
        t.input = *mode;
        t.input_pair = *pair;
    }
    p
}
fn frame(pair: usize, i: usize) -> Frame {
    [
        (pair as f32 + 1.) * 0.02 + i as f32 / 100000.,
        -(pair as f32 + 1.) * 0.04,
    ]
}
fn device(pairs: usize, length: usize) -> rtrb::Consumer<Frame> {
    let (mut tx, rx) = rtrb::RingBuffer::new(length * pairs);
    for i in 0..length {
        for pair in 0..pairs {
            tx.push(frame(pair, i)).unwrap();
        }
    }
    rx
}
fn routing(clip: &Clip) -> (Id, Channels) {
    let Content::Audio {
        asset, channels, ..
    } = clip.content
    else {
        panic!()
    };
    (asset, channels)
}

#[test]
fn disjoint_channels_monitor_and_record_in_lockstep_and_share_pcm() {
    let mut p = project(&[
        (7, Channels::Left),
        (2, Channels::Right),
        (7, Channels::Right),
    ]);
    p.set_tempo(
        120.,
        vec![TempoPoint {
            beat: 0.03,
            bpm: 96.,
        }]
        .try_into()
        .unwrap(),
    )
    .unwrap();
    let (mut c, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let mut take = Take::new(&p, 0.).unwrap();
    c.device_input(device(8, 1600), 16).unwrap();
    take.prepare(&mut c).unwrap();
    c.flags(Flags {
        monitor: true,
        ..Default::default()
    })
    .unwrap();
    c.transport(0., true, Some(0.)).unwrap();
    let mut at = 0;
    for n in [137, 79, 284, 1100] {
        let mut out = vec![SILENCE; n];
        rt.process(&mut out);
        for (i, s) in out.iter().enumerate() {
            let [l, r] = frame(7, at + i);
            assert!((s[0] - (l + r + frame(2, at + i)[1])).abs() < 1e-6);
            assert_eq!(s[0], s[1]);
        }
        at += n;
        take.collect_audio(&mut c, 2);
    }
    assert_eq!(c.input_levels(7), frame(7, 1599).map(f32::abs));
    assert_eq!(c.input_levels(2), frame(2, 1599).map(f32::abs));
    assert_eq!(c.drops(), 0);
    assert!(take.audio(0).is_none());
    for pair in [2, 7] {
        let (pcm, peaks) = take.audio(pair).unwrap();
        assert_eq!(pcm.len(), 1600);
        assert_eq!(pcm[150], frame(pair as usize, 150));
        assert_eq!(
            peaks.peak(pcm, 0, pcm.len(), Channels::Stereo),
            [pcm[0][1], pcm[1599][0]]
        );
    }
    take.stop(c.beat());
    let mut s = Session::new(p).unwrap();
    let ids = take.commit(&mut s, 8000, 2, None).unwrap();
    assert_eq!(ids.len(), 3);
    let p = s.project();
    assert_eq!(p.assets.len(), 2);
    let (high, left) = routing(p.clip(ids[0]).unwrap());
    let (low, right) = routing(p.clip(ids[1]).unwrap());
    assert_eq!((left, right), (Channels::Left, Channels::Right));
    assert_eq!(routing(p.clip(ids[2]).unwrap()), (high, Channels::Right));
    for (id, pair) in [(high, 7), (low, 2)] {
        let pcm = &p.assets[&id].frames;
        assert_eq!(pcm.len(), 1584);
        assert_eq!(pcm[0], frame(pair, 16));
        assert_eq!(pcm[1583], frame(pair, 1599));
    }
    let mut bytes = vec![];
    write_project(p, &mut bytes).unwrap();
    let restored = read_project(&bytes[..]).unwrap();
    assert_eq!(restored.tracks[0].input_pair, 7);
    assert_eq!(restored.tracks[1].input_pair, 2);
    assert!(s.undo() && s.project().assets.is_empty());
}

#[test]
fn loop_lanes_across_multiple_device_pairs_keep_matching_offsets() {
    let p = project(&[(0, Channels::Stereo), (3, Channels::Left)]);
    let (mut c, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let mut take = Take::new(&p, 0.).unwrap();
    let range = Region {
        start: 0.,
        end: 0.25,
    };
    take.repeats = Some(range);
    c.device_input(device(4, 2333), 8).unwrap();
    take.prepare(&mut c).unwrap();
    c.loop_takes(0., range).unwrap();
    rt.process(&mut vec![SILENCE; 2333]);
    take.collect_audio(&mut c, 0);
    take.stop(c.record_beat());
    let mut s = Session::new(p).unwrap();
    take.commit(&mut s, 8000, 0, None).unwrap();
    let p = s.project();
    assert_eq!(p.assets.len(), 2);
    for track in &p.tracks {
        let takes = &track.takes[0].passes;
        assert_eq!(takes.len(), 3);
        assert_eq!(track.clips[0].take, Some(takes[1].id));
        for (i, pass) in takes.iter().enumerate() {
            let Content::Audio {
                asset,
                channels,
                seconds,
                ..
            } = pass.content
            else {
                panic!()
            };
            assert_eq!(seconds, i as f64 * 0.125);
            assert_eq!(channels, track.input);
            assert_eq!(
                p.assets[&asset].frames[i * 1000],
                frame(track.input_pair as usize, i * 1000)
            );
        }
    }
}

#[test]
fn missing_physical_channels_fail_before_transport_and_overruns_pad_all_pairs() {
    let p = project(&[(0, Channels::Stereo), (1, Channels::Right)]);
    let mut take = Take::new(&p, 0.).unwrap();
    let (mut c, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    c.device_input(device(2, 300), 3).unwrap();
    assert!(take.prepare(&mut c).is_err());
    assert!(!c.playing());
    c.device_input(device(2, 33000), 4).unwrap();
    take.prepare(&mut c).unwrap();
    c.transport(0., true, Some(0.)).unwrap();
    rt.process(&mut vec![SILENCE; 32713]);
    take.collect_audio(&mut c, 0);
    assert_eq!(c.drops(), 713);
    rt.process(&mut [SILENCE; 100]);
    take.collect_audio(&mut c, 0);
    for pair in 0..2 {
        let (frames, _) = take.audio(pair).unwrap();
        assert_eq!(frames.len(), 32813);
        assert_eq!(frames[31999], frame(pair as usize, 31999));
        assert!(frames[32000..32713].iter().all(|s| *s == SILENCE));
        assert_eq!(frames[32713], frame(pair as usize, 32713));
    }
}

fn instruments(channels: &[u8]) -> Project {
    let mut p = Project::default();
    p.master_fx.clear();
    for &channel in channels {
        let id = p.add_track("Synth", Voice::Lead);
        let t = p.track_mut(id).unwrap();
        t.midi_channel = channel;
        t.armed = true;
    }
    p
}

#[test]
fn same_key_held_on_two_channels_has_independent_pedals_wheels_and_playback() {
    use nowdaw::audio::MidiEvent;
    let mut p = instruments(&[1, 16, 0, 1]);
    // The merged and doubled parts are recorded, but only the first two
    // tracks send audio to the L/R probe.
    p.tracks[0].pan = -1.;
    p.tracks[1].pan = 1.;
    p.tracks[2].mute = true;
    p.tracks[3].mute = true;
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let mut input = client.take_midi_input().unwrap();
    let mut send = |data: [u8; 3]| input.push(MidiEvent::parse(&data).unwrap()).unwrap();
    let mut take = Take::new(&p, 0.).unwrap();
    send([0xe0, 0, 96]);
    send([0xef, 0, 32]);
    rt.process(&mut [SILENCE; 80]);
    client.transport(0., true, Some(0.)).unwrap();
    let mut live = vec![SILENCE; 2600];
    send([0x90, 60, 101]);
    send([0xb0, 64, 127]);
    rt.process(&mut live[..400]);
    send([0x9f, 60, 63]);
    send([0x80, 60, 0]);
    rt.process(&mut live[400..800]);
    send([0xbf, 11, 0]);
    rt.process(&mut live[800..1200]);
    send([0xbf, 11, 127]);
    send([0x8f, 60, 0]);
    rt.process(&mut live[1200..2000]);
    send([0xb0, 64, 0]);
    rt.process(&mut live[2000..]);
    while let Some(e) = client.next_midi() {
        take.hardware(e);
    }
    take.stop(client.record_beat());
    let mut s = Session::new(p).unwrap();
    let ids = take.commit(&mut s, 8000, 0, None).unwrap();
    assert_eq!(ids.len(), 4);
    let clips: Vec<_> = ids
        .into_iter()
        .map(|id| s.project().clip(id).unwrap())
        .collect();
    assert_eq!(clips[0].notes(), clips[3].notes());
    assert_eq!(clips[0].controllers(), clips[3].controllers());
    assert_eq!(
        clips[0].notes(),
        &[Note {
            beat: 0.,
            length: 0.5,
            key: 60,
            velocity: 101
        }]
    );
    assert_eq!(clips[0].controllers().len(), 1);
    assert_eq!(clips[0].controllers()[0].value, 4096);
    assert_eq!(clips[1].notes()[0].beat, 0.1);
    assert!((clips[1].notes()[0].length - 0.2).abs() < 1e-10);
    assert_eq!(clips[1].controllers().len(), 3);
    assert_eq!(clips[1].controllers()[0].value, -4096);
    assert_eq!(clips[2].notes().len(), 2);
    assert_eq!(clips[2].notes()[1].end(), 0.5);
    assert!(live[800..1200].iter().all(|s| s[1].abs() < 1e-6));
    assert!(live[800..1200].iter().any(|s| s[0].abs() > 0.05));
    let mut replay = vec![SILENCE; live.len()];
    Graph::new(s.project(), 8000)
        .unwrap()
        .render(0, &mut replay);
    for (i, (a, b)) in live.iter().zip(replay).enumerate() {
        assert!(
            (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5,
            "frame {i} {a:?} {b:?}"
        );
    }
    assert!(s.undo());
    assert!(s.project().tracks.iter().all(|t| t.clips.is_empty()));
}

#[test]
fn channel_routing_skips_empty_replacement_punches_and_slices_loop_passes() {
    use nowdaw::audio::MidiActivity;
    let mut p = instruments(&[2, 10]);
    let old = p.id();
    p.tracks[1]
        .clips
        .push(Clip::midi(old, "Original".into(), 0., 3., vec![]));
    let mut s = Session::new(p).unwrap();
    let play = |t: &mut Take, channel, key, beat, velocity| {
        t.hardware(MidiActivity {
            channel,
            key,
            velocity,
            beat,
            recording: true,
            controller: None,
        })
    };
    let mut take = Take::new(s.project(), 0.).unwrap();
    take.punch = Some((2., true));
    play(&mut take, 2, 61, 0.1, 100);
    play(&mut take, 3, 72, 0.5, 72);
    take.stop(2.);
    assert_eq!(take.commit(&mut s, 8000, 0, None).unwrap().len(), 1);
    assert_eq!(s.project().tracks[1].clips.len(), 1);
    assert_eq!(s.project().clip(old).unwrap().length, 3.);
    let mut take = Take::new(s.project(), 0.).unwrap();
    take.repeats = Some(Region { start: 0., end: 1. });
    play(&mut take, 2, 64, 0.8, 100);
    play(&mut take, 2, 64, 1.3, 0);
    play(&mut take, 10, 36, 1.5, 96);
    let held = take
        .midi_lane(10)
        .unwrap()
        .preview(0., 1.625)
        .collect::<Vec<_>>();
    assert_eq!(
        held,
        vec![Note {
            key: 36,
            velocity: 96,
            beat: 1.5,
            length: 0.125
        }]
    );
    assert!(take.midi_lane(10).unwrap().notes.is_empty());
    assert_eq!(
        take.midi_lane(2)
            .unwrap()
            .preview(0., 1.625)
            .next()
            .unwrap()
            .key,
        64
    );
    take.stop(1.75);
    assert_eq!(take.commit(&mut s, 8000, 0, None).unwrap().len(), 2);
    let a = &s.project().tracks[0].takes[0].passes;
    let b = &s.project().tracks[1].takes[0].passes;
    assert_eq!((a.len(), b.len()), (2, 1));
    assert_eq!(a[1].notes()[0].beat, 0.);
    assert_eq!(a[1].notes()[0].key, 64);
    assert_eq!(b[0].notes()[0].beat, 0.5);
    assert_eq!(b[0].notes()[0].key, 36);
}
