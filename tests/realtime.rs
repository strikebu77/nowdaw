use nowdaw::audio::{Flags, ListenMode, Monitor, pair};
use nowdaw_engine::{dsp::*, *};

fn loop_project() -> Project {
    let mut p = Project::default();
    let t = p.add_track("Test", Voice::Audio);
    p.track_mut(t).unwrap().volume_db = 0.;
    let asset = p.add_sample(
        Sample::new(
            "source".into(),
            8000,
            (0..8000).map(|i| [i as f32 / 8000.; 2]).collect(),
        )
        .unwrap(),
    );
    p.add_audio(t, 0., asset).unwrap();
    p.cycle = Region {
        start: 0.25,
        end: 0.5,
    };
    p
}
fn channel_probe() -> Project {
    let mut p = Project::default();
    p.master_fx.clear();
    let track = p.add_track("Test", Voice::Audio);
    p.tracks[0].volume_db = 0.;
    let source =
        p.add_sample(Sample::new("probe".into(), 8000, vec![[0.75, -0.25]; 8000]).unwrap());
    p.add_audio(track, 0., source).unwrap();
    p
}

#[test]
fn listening_matrix_smooths_changes_without_altering_master_levels() {
    use ListenMode::*;
    let (mut client, mut rt) = pair(Graph::new(&channel_probe(), 8000).unwrap());
    client.transport(0., true, None).unwrap();
    let mut out = [SILENCE; 72];
    rt.process(&mut out);
    let mut previous = [0.75, -0.25];
    assert_eq!(out[71], previous);
    for (mode, expected) in [
        (Mono, [0.25; 2]),
        (Side, [0.5; 2]),
        (Right, [-0.25; 2]),
        (Left, [0.75; 2]),
        (Swap, [-0.25, 0.75]),
        (Stereo, [0.75, -0.25]),
    ] {
        client
            .monitor(Monitor {
                mode,
                ..Default::default()
            })
            .unwrap();
        rt.process(&mut out[..17]);
        rt.process(&mut out[17..]);
        for ch in 0..2 {
            assert!((out[0][ch] - previous[ch]).abs() <= 0.026);
            assert!((out[19][ch] - (expected[ch] + previous[ch]) / 2.).abs() < 1e-6);
        }
        assert!(out[39..].iter().all(|v| *v == expected));
        assert_eq!(client.peek(MAX_TRACKS), [0.75, 0.25]);
        previous = expected;
    }
    client
        .monitor(Monitor {
            dim: true,
            level_db: -3.,
            ..Default::default()
        })
        .unwrap();
    rt.process(&mut out);
    assert_eq!(out[71], [0.75 * db(-21.), -0.25 * db(-21.)]);
    for level_db in [1., -61., f32::NAN] {
        assert!(
            client
                .monitor(Monitor {
                    level_db,
                    ..Default::default()
                })
                .is_err()
        );
    }
}

#[test]
fn monitor_mute_includes_cues_and_click_but_leaves_the_input_and_meter_live() {
    let mut p = channel_probe();
    p.tracks[0].armed = true;
    let (mut c, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    c.monitor(Monitor {
        mute: true,
        ..Default::default()
    })
    .unwrap();
    let mut out = [SILENCE; 166];
    c.preview_asset(p.assets.keys().next().copied()).unwrap();
    rt.process(&mut out);
    assert!(c.audition().is_some());
    assert!(out.iter().all(|v| *v == SILENCE));
    let (mut tx, rx) = rtrb::RingBuffer::new(out.len());
    for _ in 0..out.len() {
        tx.push([0.03, 0.02]).unwrap();
    }
    c.input(Some(rx)).unwrap();
    c.flags(Flags {
        monitor: true,
        click: true,
        ..Default::default()
    })
    .unwrap();
    c.transport(0., true, Some(0.)).unwrap();
    rt.process(&mut out);
    assert!(out.iter().all(|v| *v == SILENCE));
    assert!(c.peek(MAX_TRACKS)[0] > 0.7);
    let mut take = vec![];
    c.captured(&mut take);
    assert_eq!(take, vec![[0.03, 0.02]; 166]);
}
#[test]
fn loop_wraps_inside_a_hardware_callback() {
    let p = loop_project();
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    client
        .flags(Flags {
            cycle: true,
            ..Default::default()
        })
        .unwrap();
    client.transport(0.25, true, None).unwrap();
    let mut out = vec![SILENCE; 2151];
    rt.process(&mut out);
    assert_eq!(&out[..1000], &out[1000..2000]);
    assert_eq!(&out[2000..], &out[..151]);
    assert_eq!(client.beat(), 1151. / 4000.);
    client.transport(0., false, None).unwrap();
    rt.process(&mut out);
    assert!(out.iter().all(|x| *x == SILENCE));
}
#[test]
fn count_in_records_dry_audio_once_and_stops_at_exact_frame() {
    let mut p = loop_project();
    p.tracks[0].armed = true;
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let (mut tx, rx) = rtrb::RingBuffer::new(2400);
    for i in 0..2400 {
        tx.push([i as f32 / 2400., 0.]).unwrap();
    }
    client.input(Some(rx)).unwrap();
    client
        .flags(Flags {
            cycle: true,
            click: true,
            monitor: true,
        })
        .unwrap();
    client.transport(-0.25, true, Some(0.)).unwrap();
    let mut out = [SILENCE; 2137];
    rt.process(&mut out);
    let mut frames = vec![];
    client.captured(&mut frames);
    assert_eq!(frames.len(), 1137);
    assert_eq!(frames.first().unwrap(), &[1000. / 2400., 0.]);
    assert_eq!(frames.last().unwrap(), &[2136. / 2400., 0.]);
    assert_eq!(client.drops(), 0);
    client.transport(client.beat(), false, None).unwrap();
    assert!(!client.synced());
    rt.process(&mut out);
    assert!(client.synced());
    client.captured(&mut frames);
    assert_eq!(frames.len(), 1137);
}
#[test]
fn graph_changes_keep_musical_position_and_preview_notes_release() {
    let mut p = Project::default();
    let t = p.add_track("Instrument", Voice::Keys);
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    client.transport(8., false, None).unwrap();
    rt.process(&mut [SILENCE; 256]);
    p.set_bpm(60.).unwrap();
    client.update(Graph::new(&p, 8000).unwrap(), false).unwrap();
    client.note(t, 64, 100).unwrap();
    let mut out = [SILENCE; 8000];
    rt.process(&mut out);
    assert_eq!(client.beat(), 8.);
    assert!(out.iter().any(|s| s[0].abs() > 0.05));
    client.note(t, 64, 0).unwrap();
    rt.process(&mut out);
    assert!(out[4000..].iter().all(|s| *s == SILENCE));
    client.collect();
}

#[test]
fn hardware_wheels_record_with_sustain_and_replay_at_the_same_clock() {
    use nowdaw::audio::{MidiEvent, Take};
    let mut p = Project::default();
    p.master_fx.clear();
    let t = p.add_track("Lead", Voice::Lead);
    p.track_mut(t).unwrap().armed = true;
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let mut input = client.take_midi_input().unwrap();
    let mut send = |data: [u8; 3]| input.push(MidiEvent::parse(&data).unwrap()).unwrap();
    let mut take = Take::new(&p, 0.).unwrap();
    // The wheel is already raised when Record is pressed.
    send([0xe3, 0, 96]);
    rt.process(&mut [SILENCE; 73]);
    client.transport(0., true, Some(0.)).unwrap();
    send([0x93, 60, 92]);
    send([0xb3, 64, 127]);
    let mut live = vec![SILENCE; 2450];
    rt.process(&mut live[..600]);
    send([0x83, 60, 0]);
    send([0xe3, 0, 64]);
    send([0xb3, 1, 57]);
    rt.process(&mut live[600..1271]);
    send([0xb3, 11, 0]);
    rt.process(&mut live[1271..1400]);
    send([0xb3, 11, 127]);
    rt.process(&mut live[1400..2400]);
    send([0xb3, 64, 0]);
    rt.process(&mut live[2400..]);
    while let Some(e) = client.next_midi() {
        if e.recording {
            if let Some((c, v)) = e.controller {
                take.control(e.beat, c, v);
            } else {
                take.midi(e.beat, e.key, e.velocity);
            }
        }
    }
    assert_eq!(take.midi_lane(0).unwrap().notes[0].length, 0.6);
    assert_eq!(take.midi_lane(0).unwrap().controllers.len(), 5);
    assert_eq!(take.midi_lane(0).unwrap().controllers[0].value, 4096);
    assert!(live[1271..1400].iter().all(|s| *s == SILENCE));
    take.stop(client.record_beat());
    let mut s = Session::new(p).unwrap();
    take.commit(&mut s, 8000, 0, None).unwrap();
    let mut audio = vec![SILENCE; 2450];
    Graph::new(s.project(), 8000).unwrap().render(0, &mut audio);
    for (i, (a, b)) in live.iter().zip(audio).enumerate() {
        assert!((a[0] - b[0]).abs() < 1e-5, "frame {i} {a:?} {b:?}");
    }
}

#[test]
fn midi_drives_audio_and_records_sustain_at_the_engine_clock() {
    use nowdaw::audio::{MidiEvent, Take};
    let mut p = Project::default();
    let t = p.add_track("Synth", Voice::Keys);
    p.track_mut(t).unwrap().armed = true;
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let mut input = client.take_midi_input().unwrap();
    let mut send = |data: [u8; 3]| input.push(MidiEvent::parse(&data).unwrap()).unwrap();
    let mut take = Take::new(&p, 2.).unwrap();
    client.transport(2., true, Some(2.)).unwrap();
    send([0x90, 60, 90]);
    rt.process(&mut [SILENCE; 200]);
    send([0xb0, 64, 127]);
    send([0x80, 60, 10]);
    let mut audio = [SILENCE; 1800];
    rt.process(&mut audio);
    assert!(audio.iter().any(|s| s[0].abs() > 0.05));
    send([0xb0, 64, 0]);
    rt.process(&mut [SILENCE; 64]);
    // The UI can be busy for the entire performance.
    while let Some(e) = client.next_midi() {
        assert!(e.recording);
        take.midi(e.beat, e.key, e.velocity);
    }
    assert_eq!(
        take.midi_lane(0).unwrap().notes,
        vec![Note {
            beat: 0.,
            length: 0.5,
            key: 60,
            velocity: 90
        }]
    );
    send([0x91, 65, 90]);
    send([0x92, 65, 100]);
    send([0x91, 65, 0]);
    rt.process(&mut [SILENCE; 64]);
    assert_eq!(client.next_midi().unwrap().velocity, 90);
    assert_eq!(client.next_midi().unwrap().velocity, 100);
    assert!(client.next_midi().is_none());
    send([0xb2, 123, 0]);
    rt.process(&mut [SILENCE; 64]);
    let last = client.next_midi().unwrap();
    assert_eq!((last.key, last.velocity), (65, 0));
    assert!(MidiEvent::parse(&[0x90, 72]).is_none());
    assert!(MidiEvent::parse(&[0x90, 128, 100]).is_none());
}

#[test]
fn live_midi_follows_selected_instrument_without_arming() {
    use nowdaw::audio::MidiEvent;
    let mut p = Project::default();
    let t = p.add_track("Lead", Voice::Lead);
    p.add_track("Keys", Voice::Keys);
    let (mut client, mut rt) = pair(Graph::new(&p, 48000).unwrap());
    client.target(t);
    let mut keys = client.take_midi_input().unwrap();
    keys.push(MidiEvent::parse(&[0x93, 65, 100]).unwrap())
        .unwrap();
    rt.process(&mut [SILENCE; 1024]);
    assert!(client.peek(0)[0] > 0.);
    assert_eq!(client.peek(1), SILENCE);
    assert!(!client.next_midi().unwrap().recording);
}

#[test]
fn media_preview_resamples_without_seeking_or_recording() {
    let p = loop_project();
    let id = *p.assets.keys().next().unwrap();
    let (mut client, mut rt) = pair(Graph::new(&p, 16000).unwrap());
    client.preview_asset(Some(id)).unwrap();
    let mut out = vec![SILENCE; 8000];
    rt.process(&mut out);
    assert_eq!(client.audition(), Some((id, 0.5)));
    assert!(out[7000][0] > 0.05 && out[7000][0] < 0.15);
    assert!(!client.playing() && client.beat() == 0.);
    rt.process(&mut out);
    assert_eq!(client.audition(), None);
    assert_eq!(out.last(), Some(&SILENCE));
    client.preview_asset(Some(id)).unwrap();
    rt.process(&mut out);
    client.transport(0., true, Some(0.)).unwrap();
    client.preview_asset(Some(id)).unwrap();
    rt.process(&mut out);
    assert!(client.audition().is_none());
    let mut captured = vec![];
    client.captured(&mut captured);
    assert!(captured.is_empty());
}

#[test]
fn two_mono_inputs_share_one_stereo_take_and_match_monitoring() {
    use nowdaw::audio::Take;
    let mut p = Project::default();
    p.master_fx.clear();
    let mut ids = vec![];
    for (name, input) in [("Voice", Channels::Left), ("Guitar", Channels::Right)] {
        let id = p.add_track(name, Voice::Audio);
        let t = p.track_mut(id).unwrap();
        t.armed = true;
        t.volume_db = 0.;
        t.pan = if input == Channels::Left { -1. } else { 1. };
        t.input = input;
        ids.push(id);
    }
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let (mut send, input) = rtrb::RingBuffer::new(2048);
    let frame = [0.35, -0.23];
    for _ in 0..2048 {
        send.push(frame).unwrap();
    }
    client.input(Some(input)).unwrap();
    client
        .flags(Flags {
            monitor: true,
            ..Default::default()
        })
        .unwrap();
    client.transport(0., true, Some(0.)).unwrap();
    let mut monitor = vec![SILENCE; 1500];
    rt.process(&mut monitor);
    assert!(monitor.iter().all(|s| *s == frame));
    let mut take = Take::new(&p, 0.).unwrap();
    client.captured(&mut take.frames);
    take.stop(client.beat());
    let mut s = Session::new(p).unwrap();
    let clips = take.commit(&mut s, 8000, 0, None).unwrap();
    assert_eq!(s.project().assets.len(), 1);
    assert_eq!(clips.len(), 2);
    let sample = s.project().assets.values().next().unwrap();
    assert_eq!(sample.peak_for(0., 1., Channels::Left), [0., 0.35]);
    assert_eq!(sample.peak_for(0., 1., Channels::Right), [-0.23, 0.]);
    let mut p = s.project().clone();
    for t in &mut p.tracks {
        t.armed = false;
        t.input = Channels::Stereo;
    }
    let mut after = vec![SILENCE; monitor.len()];
    Graph::new(&p, 8000).unwrap().render(0, &mut after);
    assert_eq!(monitor, after);
    p.track_mut(ids[1]).unwrap().mute = true;
    Graph::new(&p, 8000).unwrap().render(0, &mut after);
    assert!(after.iter().all(|s| *s == [0.35, 0.]));
}

#[test]
fn punch_replaces_only_the_recorded_region_and_stops_between_buffers() {
    use nowdaw::audio::Take;
    let mut p = loop_project();
    p.master_fx.clear();
    p.tracks[0].armed = true;
    p.tracks[0].clips[0].fades = [0.6, 0.9];
    let mut before = vec![SILENCE; 8000];
    Graph::new(&p, 8000).unwrap().render(0, &mut before);
    let region = Region {
        start: 0.3,
        end: 1.10125,
    };
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    let (mut send, input) = rtrb::RingBuffer::new(7000);
    for _ in 0..7000 {
        send.push([-0.7, 0.125]).unwrap();
    }
    client
        .flags(Flags {
            cycle: true,
            ..Default::default()
        })
        .unwrap();
    client.input(Some(input)).unwrap();
    client.punch(0., region, true).unwrap();
    let mut block = vec![SILENCE; 6000];
    rt.process(&mut block);
    assert!(!client.playing());
    assert_eq!(client.beat(), region.end);
    // The automatic count-in click occupies the first 42 ms of the pulse.
    assert!(block[..336].iter().any(|x| x[0].abs() > 0.2));
    assert_eq!(&block[336..1200], &before[336..1200]);
    assert!(block[1200..].iter().all(|s| *s == SILENCE));
    let mut take = Take::new(&p, region.start).unwrap();
    take.punch = Some((region.end, true));
    client.captured(&mut take.frames);
    assert_eq!(take.frames.len(), 3205);
    take.stop(region.end);
    let mut s = Session::new(p).unwrap();
    take.commit(&mut s, 8000, 0, None).unwrap();
    let mut after = vec![SILENCE; 8000];
    Graph::new(s.project(), 8000).unwrap().render(0, &mut after);
    assert_eq!(&after[..1200], &before[..1200]);
    assert!(after[1200..4405].iter().all(|s| *s == [-0.7, 0.125]));
    assert_eq!(&after[4405..], &before[4405..]);
    assert_eq!(s.project().tracks[0].clips.len(), 3);
    assert!(s.undo() && s.project().tracks[0].clips.len() == 1);
    assert!(!s.dirty());
}
#[test]
fn punch_preserves_empty_audio_takes_and_closes_held_notes_at_the_out_point() {
    use nowdaw::audio::Take;
    let mut p = loop_project();
    let keys = p.add_track("Keys", Voice::Keys);
    p.track_mut(keys).unwrap().armed = true;
    p.tracks[0].armed = true;
    let mut take = Take::new(&p, 0.5).unwrap();
    take.punch = Some((1.375, true));
    take.midi(0., 60, 80);
    take.stop(1.6);
    let mut session = Session::new(p).unwrap();
    let clips = take.commit(&mut session, 8000, 0, None).unwrap();
    assert_eq!(clips.len(), 1);
    let c = session.project().clip(clips[0]).unwrap();
    assert_eq!(c.length, 0.875);
    assert_eq!(c.notes()[0].beat, 0.);
    assert_eq!(c.notes()[0].length, 0.875);
    assert_eq!(session.project().tracks[0].clips[0].length, 2.);
}

#[test]
fn overrun_leaves_silence_without_shifting_later_audio_or_the_next_take() {
    let (mut client, mut rt) = pair(Graph::new(&loop_project(), 8000).unwrap());
    let (mut tx, rx) = rtrb::RingBuffer::new(36000);
    for _ in 0..36000 {
        tx.push([0.75, -0.5]).unwrap();
    }
    client.input(Some(rx)).unwrap();
    client.transport(0., true, Some(0.)).unwrap();
    rt.process(&mut vec![SILENCE; 34101]);
    let mut frames = vec![];
    client.captured(&mut frames);
    assert_eq!(frames.len(), 34101);
    assert_eq!(client.drops(), 2101);
    assert_eq!(frames[31999], [0.75, -0.5]);
    assert!(frames[32000..].iter().all(|f| *f == SILENCE));
    rt.process(&mut [SILENCE; 800]);
    client.captured(&mut frames);
    assert_eq!(frames.len(), 34901);
    assert_eq!(frames[34101], [0.75, -0.5]);
    client.transport(0., false, None).unwrap();
    rt.process(&mut [SILENCE; 80]);
    client.transport(0., true, Some(0.)).unwrap();
    rt.process(&mut [SILENCE; 800]);
    frames.clear();
    client.capture_into(&mut frames, 200);
    assert_eq!(frames, vec![[0.75, -0.5]; 200]);
    rt.process(&mut [SILENCE; 10]);
    frames.clear();
    client.captured(&mut frames);
    assert_eq!(frames, vec![[0.75, -0.5]; 10]);
}

#[test]
fn variable_tempo_click_punch_and_cycle_are_frame_exact() {
    let mut p = Project::default();
    p.cycle = Region {
        start: 0.5,
        end: 2.,
    };
    p.set_tempo(
        120.,
        vec![TempoPoint { beat: 1., bpm: 60. }].try_into().unwrap(),
    )
    .unwrap();
    let (mut c, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    c.flags(Flags {
        click: true,
        ..Default::default()
    })
    .unwrap();
    c.transport(0., true, None).unwrap();
    let mut out = vec![SILENCE; 12601];
    rt.process(&mut out);
    for i in [0, 4000, 12000] {
        assert!(out[i + 1][0].abs() > 0.1);
    }
    assert_eq!(out[8001], SILENCE);
    assert!((c.beat() - 2.075125).abs() < 1e-10);
    c.flags(Flags {
        cycle: true,
        click: true,
        monitor: false,
    })
    .unwrap();
    c.transport(0.5, true, None).unwrap();
    let mut out = vec![SILENCE; 20043];
    rt.process(&mut out);
    assert_eq!(&out[..10000], &out[10000..20000]);
    assert!((c.beat() - 0.51075).abs() < 1e-10);
    p.add_track("Recording", Voice::Audio);
    p.tracks[0].armed = true;
    c.update(Graph::new(&p, 8000).unwrap(), false).unwrap();
    let (mut send, rx) = rtrb::RingBuffer::new(12000);
    for i in 0..12000 {
        send.push([i as f32 / 12000.; 2]).unwrap();
    }
    c.input(Some(rx)).unwrap();
    c.punch(0., p.cycle, false).unwrap();
    rt.process(&mut out[..12347]);
    let mut frames = vec![];
    c.captured(&mut frames);
    assert_eq!(frames.len(), 10000);
    assert_eq!(frames[0], [2000. / 12000.; 2]);
    assert!(!c.playing());
    assert_eq!(c.beat(), 2.);
}

#[test]
fn metronome_resets_accent_and_pulse_at_a_midbar_change() {
    let mut p = Project::default();
    p.set_tempo(
        120.,
        vec![TempoPoint { beat: 1., bpm: 60. }].try_into().unwrap(),
    )
    .unwrap();
    p.meter_changes = vec![MeterPoint {
        beat: 1.25,
        meter: Meter { beats: 3, unit: 8 },
    }]
    .try_into()
    .unwrap();
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    client
        .flags(Flags {
            click: true,
            ..Default::default()
        })
        .unwrap();
    client.transport(0., true, None).unwrap();
    let mut out = vec![SILENCE; 18500];
    for chunk in out.chunks_mut(101) {
        rt.process(chunk);
    }
    for i in [6000, 18000] {
        assert_eq!(out[..340], out[i..i + 340]);
    }
    for i in [10000, 14000] {
        assert_eq!(out[4000..4340], out[i..i + 340]);
    }
    for i in [8000, 12000, 16000] {
        assert_eq!(out[i + 1], SILENCE);
    }
    assert_ne!(out[1], out[4001]);
}

#[test]
fn live_one_shot_keeps_playing_after_key_up_and_loop_cue_stops_independently() {
    let mut p = channel_probe();
    let asset = *p.assets.keys().next().unwrap();
    let kit = p.add_track("Kit", Voice::Drums);
    p.track_mut(kit).unwrap().volume_db = 0.;
    p.track_mut(kit).unwrap().instrument.release = 0.;
    let mut zone = SampleZone {
        start: 500,
        end: Some(2100),
        channels: Channels::Right,
        ..SampleZone::one_shot()
    };
    p.map_sample(kit, Some(36), Some(asset), Some(zone))
        .unwrap();
    let (mut client, mut rt) = pair(Graph::new(&p, 8000).unwrap());
    client.note(kit, 36, 127).unwrap();
    let mut audio = vec![SILENCE; 2000];
    rt.process(&mut audio[..50]);
    client.note(kit, 36, 0).unwrap();
    rt.process(&mut audio[50..]);
    assert_eq!(audio[1543], [-0.25; 2]);
    assert_eq!(audio[1780], SILENCE);
    client.note(kit, 36, 127).unwrap();
    rt.process(&mut audio[..50]);
    client.all_off();
    rt.process(&mut audio[50..300]);
    assert_eq!(audio[60], SILENCE);
    zone.mode = Playback::Loop;
    client.preview_zone(Some(DrumPad { asset, zone })).unwrap();
    rt.process(&mut audio);
    assert_eq!(audio[1800], [-0.0625; 2]);
    assert_eq!(client.audition().unwrap().0, asset);
    client.preview_asset(None).unwrap();
    rt.process(&mut audio);
    assert!(audio.iter().all(|s| *s == SILENCE));
}
