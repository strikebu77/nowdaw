use nowdaw::audio::{Flags, pair};
use nowdaw_engine::{dsp::*, *};

struct TestDelay {
    line: Vec<Frame>,
    pos: usize,
}
impl TestDelay {
    fn boxed(n: usize) -> Box<dyn Plugin> {
        Box::new(Self {
            line: vec![SILENCE; n],
            pos: 0,
        })
    }
}
impl Plugin for TestDelay {
    fn process(&mut self, data: &mut [Frame], _: &[Parameter], _: Time, _: &[PluginNote]) -> bool {
        for frame in data {
            std::mem::swap(frame, &mut self.line[self.pos]);
            self.pos = (self.pos + 1) % self.line.len();
        }
        true
    }
    fn reset(&mut self) {
        self.line.fill(SILENCE);
        self.pos = 0;
    }
}
fn test_insert(p: &mut Project) -> Effect {
    let mut fx = Effect::new(p.id(), FxKind::Clap);
    fx.params[3] = 0.5;
    fx.external = Some(Box::new(External {
        path: "test.clap".to_string(),
        identifier: "delay".to_string(),
        name: "Test delay".into(),
        instrument: false,
        state: None,
        params: vec![],
    }));
    fx
}
fn aligned() -> Graph {
    let mut p = Project::default();
    let mut impulse = vec![SILENCE; 1201];
    impulse[0] = [0.25, -0.25];
    impulse[1200] = [-0.125, 0.125];
    let asset = p.add_sample(Sample::new("Impulse".into(), 8000, impulse).unwrap());
    for name in ["Dry", "Buffered"] {
        let t = p.add_track(name, Voice::Audio);
        p.add_audio(t, 0., asset).unwrap();
        p.track_mut(t).unwrap().volume_db = 0.;
    }
    let a = test_insert(&mut p);
    let b = test_insert(&mut p);
    let master = test_insert(&mut p);
    let ids = [(a.id, 300), (b.id, 17), (master.id, 255)];
    p.tracks[1].effects = vec![a, b];
    p.master_fx = vec![master];
    p.cycle = Region {
        start: 0.,
        end: p.end(),
    };
    let mut g = Graph::new(&p, 8000).unwrap();
    for (id, latency) in ids {
        g.attach_timed(id, id, Some(TestDelay::boxed(latency)), latency)
            .unwrap();
    }
    assert_eq!(g.latency(), 572);
    g
}
#[test]
fn delay_compensates_dry_wet_track_sum_master_and_export_boundaries() {
    let mut g = aligned();
    let mut raw = vec![SILENCE; 1900];
    g.render(0, &mut raw);
    assert_eq!(raw[572], [0.5, -0.5]);
    assert_eq!(raw[1772], [-0.25, 0.25]);
    assert_eq!(raw.iter().filter(|s| **s != SILENCE).count(), 2);
    let bounce = Bounce {
        rate: 8000,
        format: WavFormat::Float32,
        tail: 0.,
        range: None,
    };
    let bytes = bounce.write(&mut g, vec![], |_| true).unwrap();
    let rendered = decode_audio("master.wav", bytes).unwrap();
    assert_eq!(rendered.frames.as_slice(), &raw[572..1773]);
}
#[test]
fn latency_clock_follows_audible_loop_and_capture() {
    let (mut client, mut rt) = pair(aligned());
    client
        .flags(Flags {
            cycle: true,
            ..Default::default()
        })
        .unwrap();
    client.transport(0., true, None).unwrap();
    let mut out = vec![SILENCE; 572 + 1201 * 2 + 12];
    rt.process(&mut out);
    assert_eq!(&out[572..1773], &out[1773..2974]);
    assert_eq!(out[2974], [0.5, -0.5]);
    assert_eq!(client.beat(), frame_beat(12, 120., 8000));
    let (mut tx, rx) = rtrb::RingBuffer::new(1000);
    for i in 0..1000 {
        tx.push([i as f32 / 1000.; 2]).unwrap();
    }
    client.input(Some(rx)).unwrap();
    client.transport(-0.02, true, Some(0.)).unwrap();
    rt.process(&mut out[..1000]);
    let mut take = vec![];
    client.captured(&mut take);
    assert_eq!(take.len(), 348);
    assert_eq!(take[0], [0.652; 2]);
}

#[test]
fn nested_group_latency_aligns_members_sends_and_automation() {
    let mut p = Project::default();
    p.master_fx.clear();
    let mut samples = vec![SILENCE; 8000];
    for i in [0, 511, 4096] {
        samples[i] = [0.15, -0.1];
    }
    let asset = p.add_sample(Sample::new("Clicks".into(), 8000, samples).unwrap());
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|name| {
        let t = p.add_track(name, Voice::Audio);
        p.add_audio(t, 0., asset).unwrap();
        t
    });
    let group = p.group(&[a, b], "Group").unwrap();
    let nested = p.group(&[group, c], "Nested").unwrap();
    for id in [a, b, c, d, group, nested] {
        let t = p.track_mut(id).unwrap();
        t.sends = [0.35, 0.27];
        t.automation[0] = vec![
            Point {
                beat: 0.,
                value: 0.,
            },
            Point {
                beat: 2.,
                value: -9.,
            },
        ];
        t.automation[2] = vec![
            Point {
                beat: 0.,
                value: 0.2,
            },
            Point {
                beat: 2.,
                value: 0.8,
            },
        ];
    }
    let mut expected = vec![SILENCE; 8000];
    Graph::new(&p, 8000).unwrap().render(0, &mut expected);
    let mut delays = Vec::new();
    for (track, length) in [
        (nested, 87),
        (a, 140),
        (c, 187),
        (group, 201),
        (d, 24),
        (0, 11),
    ] {
        let e = test_insert(&mut p);
        delays.push((e.id, length));
        p.fx_mut(track).unwrap().push(e);
    }
    p.tracks.reverse();
    let mut graph = Graph::new(&p, 8000).unwrap();
    for (id, length) in delays {
        graph
            .attach_timed(id, id, Some(TestDelay::boxed(length)), length)
            .unwrap();
    }
    assert_eq!(graph.latency(), 140 + 201 + 87 + 11);
    let mut delayed = vec![SILENCE; 8000 + graph.latency()];
    for (i, data) in delayed.chunks_mut(103).enumerate() {
        graph.render((i * 103) as i64, data);
    }
    assert!(delayed[..graph.latency()].iter().all(|s| *s == SILENCE));
    for (i, (a, b)) in expected.iter().zip(&delayed[graph.latency()..]).enumerate() {
        for k in 0..2 {
            assert!((a[k] - b[k]).abs() < 1e-6, "frame {i}: {a:?} vs {b:?}");
        }
    }
}

#[test]
fn compressors_align_late_key_or_late_program_before_gain_detection() {
    let mut p = Project::default();
    p.master_fx.clear();
    p.set_tempo(
        120.,
        vec![TempoPoint {
            beat: 0.6,
            bpm: 93.,
        }]
        .try_into()
        .unwrap(),
    )
    .unwrap();
    let main = p.add_track("Pad", Voice::Audio);
    let key = p.add_track("Key", Voice::Audio);
    let pad = p.add_sample(Sample::new("Pad".into(), 8000, vec![[0.125, -0.1]; 8400]).unwrap());
    let kicks = p.add_sample(
        Sample::new(
            "Key".into(),
            8000,
            (0..8400)
                .map(|i| {
                    if (i + 37) % 833 < 110 {
                        [0.9; 2]
                    } else {
                        SILENCE
                    }
                })
                .collect(),
        )
        .unwrap(),
    );
    p.add_audio(main, 0., pad).unwrap();
    p.add_audio(key, 0., kicks).unwrap();
    let bus = p.group(&[key], "Key bus").unwrap();
    p.track_mut(bus).unwrap().mute = true;
    let mut duck = Effect::new(p.id(), FxKind::Compressor);
    duck.sidechain = Some(bus);
    duck.automation[0] = vec![
        Point {
            beat: 0.,
            value: 0.72,
        },
        Point {
            beat: 2.,
            value: 0.23,
        },
    ]
    .into();
    p.track_mut(main).unwrap().effects.push(duck);
    let mut expected = vec![SILENCE; 8400];
    Graph::new(&p, 8000).unwrap().render(0, &mut expected);
    assert!(expected[68][0] < expected[570][0]);
    for (a, b) in [(31, 397), (512, 75), (39, 39)] {
        let mut p = p.clone();
        let program = test_insert(&mut p);
        let detector = test_insert(&mut p);
        let post = test_insert(&mut p);
        let latencies = [(program.id, a), (detector.id, b), (post.id, 211)];
        p.track_mut(main).unwrap().effects.insert(0, program);
        p.track_mut(main).unwrap().effects.push(post);
        p.track_mut(bus).unwrap().effects.push(detector);
        let mut graph = Graph::new(&p, 8000).unwrap();
        for (id, len) in latencies {
            graph
                .attach_timed(id, id, Some(TestDelay::boxed(len)), len)
                .unwrap();
        }
        assert_eq!(graph.latency(), a.max(b) + 211);
        let mut delayed = vec![SILENCE; expected.len() + graph.latency()];
        for (i, slice) in delayed.chunks_mut(73).enumerate() {
            graph.render((i * 73) as i64, slice);
        }
        for (i, (x, y)) in expected.iter().zip(&delayed[graph.latency()..]).enumerate() {
            assert!((x[0] - y[0]).abs() < 1e-6, "{a}, {b} at {i} {x:?} vs {y:?}");
        }
    }
}

#[test]
fn transport_changes_at_the_exact_sample_each_plugin_receives_the_new_tempo_and_meter() {
    struct ClockProbe;
    impl Plugin for ClockProbe {
        fn reset(&mut self) {}
        fn process(
            &mut self,
            data: &mut [Frame],
            _params: &[Parameter],
            time: Time,
            _notes: &[PluginNote],
        ) -> bool {
            let end = time.frame + data.len() as i64;
            assert!(
                time.frame >= 4000 || end <= 4000,
                "a block straddled the tempo change"
            );
            let bpm = if time.frame < 4000 { 120. } else { 60. };
            assert_eq!(time.bpm, bpm);
            assert!(
                time.frame >= 4050 || end <= 4050,
                "a block straddled a signature"
            );
            if time.frame < 4050 {
                assert_eq!(time.meter, Meter::default());
            } else {
                assert_eq!(time.meter, Meter { beats: 7, unit: 8 });
                assert_eq!(time.downbeat(), (1.00625, 1));
            }
            let at = if time.frame < 4000 {
                time.frame as f64 / 4000.
            } else {
                1. + (time.frame - 4000) as f64 / 8000.
            };
            assert!((time.beat() - at).abs() < 1e-10);
            for s in data {
                s[0] = bpm as f32 / 240.;
            }
            true
        }
    }
    let mut p = Project::default();
    let track = p.add_track("Test", Voice::Audio);
    let bus = p.group(&[track], "Bus").unwrap();
    p.set_tempo(
        120.,
        vec![TempoPoint { beat: 1., bpm: 60. }].try_into().unwrap(),
    )
    .unwrap();
    p.meter_changes = vec![MeterPoint {
        beat: 1.00625,
        meter: Meter { beats: 7, unit: 8 },
    }]
    .try_into()
    .unwrap();
    let delay = test_insert(&mut p);
    let mut probe = test_insert(&mut p);
    probe.params[3] = 1.;
    let ids = (delay.id, probe.id);
    p.track_mut(track).unwrap().effects.push(delay);
    p.track_mut(bus).unwrap().effects.push(probe);
    p.master_fx.clear();
    let mut graph = Graph::new(&p, 8000).unwrap();
    graph
        .attach_timed(ids.0, 1, Some(TestDelay::boxed(117)), 117)
        .unwrap();
    graph.attach(ids.1, 2, Some(Box::new(ClockProbe))).unwrap();
    let mut out = vec![SILENCE; 4500];
    graph.render(0, &mut out);
    assert!(!graph.plugin_fault);
    assert!(out[..4117].iter().all(|s| s[0] == 0.5));
    assert!(out[4117..].iter().all(|s| s[0] == 0.25));
}
