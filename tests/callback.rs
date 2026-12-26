//! Exercise the real callback with a thread-local allocator probe. Other test
//! threads, the device drivers and external plugin code are outside this check.
use nowdaw::audio::{Flags, ListenMode, Monitor, Realtime, pair};
use nowdaw_engine::{dsp::*, *};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static ACTIVITY: Cell<Option<u32>> = const { Cell::new(None) };
}
struct Count;
fn accessed() {
    let _ = ACTIVITY.try_with(|count| {
        if let Some(n) = count.get() {
            count.set(Some(n.saturating_add(1)));
        }
    });
}
// SAFETY: the allocator forwards the same pointer and layout to System.
// The bookkeeping uses only a preinitialized thread-local integer.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        accessed();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        accessed();
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOC: Count = Count;
fn process(rt: &mut Realtime) {
    let mut buffer = [SILENCE; 1073];
    ACTIVITY.set(Some(0));
    rt.process(&mut buffer);
    let touches = ACTIVITY.replace(None);
    assert_eq!(
        touches,
        Some(0),
        "callback must neither allocate nor free memory"
    );
    assert!(buffer.iter().flatten().all(|s| s.is_finite()));
}

#[test]
fn no_heap_activity_in_the_audio_callback() {
    let mut p = starter();
    p.tracks[2].midi_channel = 1;
    p.tracks[2].armed = true;
    p.master_fx[0].automation[0] = vec![
        Point {
            beat: 0.,
            value: 0.,
        },
        Point {
            beat: 4.,
            value: 0.8,
        },
    ]
    .into();
    p.set_tempo(
        p.bpm,
        vec![
            TempoPoint {
                beat: 0.005,
                bpm: 121.,
            },
            TempoPoint {
                beat: 8.,
                bpm: 101.,
            },
        ]
        .try_into()
        .unwrap(),
    )
    .unwrap();
    p.meter_changes = vec![MeterPoint {
        beat: 0.007,
        meter: Meter { beats: 7, unit: 8 },
    }]
    .try_into()
    .unwrap();
    let bus = p.group(&[p.tracks[0].id, p.tracks[3].id], "Group").unwrap();
    p.group(&[bus, p.tracks[1].id], "Nested").unwrap();
    let mut comp = Effect::new(p.id(), FxKind::Compressor);
    comp.sidechain = Some(bus);
    p.tracks[2].effects.push(comp);
    let kit = p.sample_clip(p.tracks[0].clips[0].id, true).unwrap();
    let pad = p.track(kit).unwrap().instrument.pads[&36];
    let rate = 48000;
    let (mut client, mut rt) = pair(Graph::new(&p, rate).unwrap());
    process(&mut rt);
    client.preview_zone(Some(pad)).unwrap();
    client.note(kit, 36, 110).unwrap();
    process(&mut rt);
    client.note(kit, 36, 0).unwrap();
    client
        .preview_asset(p.assets.keys().next().copied())
        .unwrap();
    process(&mut rt);
    client.transport(0., true, None).unwrap();
    let t = p.tracks[2].id;
    client.note(t, 61, 97).unwrap();
    client.target(t);
    let mut keys = client.take_midi_input().unwrap();
    for msg in [
        [0x90, 52, 97],
        [0xb0, 64, 127],
        [0xe0, 17, 95],
        [0xb0, 1, 77],
        [0xb0, 11, 101],
        [0x80, 52, 0],
    ] {
        keys.push(nowdaw::audio::MidiEvent::parse(&msg).unwrap())
            .unwrap();
    }
    process(&mut rt);
    let (mut samples, rx) = rtrb::RingBuffer::new(2048);
    for _ in 0..2048 {
        samples.push([0.03; 2]).unwrap()
    }
    client.input(Some(rx)).unwrap();
    client
        .monitor(Monitor {
            mode: ListenMode::Side,
            dim: true,
            ..Default::default()
        })
        .unwrap();
    client
        .flags(Flags {
            monitor: true,
            click: true,
            cycle: true,
        })
        .unwrap();
    client.transport(-0.02, true, Some(0.)).unwrap();
    process(&mut rt);
    client.note(t, 61, 0).unwrap();
    client.note(t, 70, 100).unwrap();
    keys.push(nowdaw::audio::MidiEvent::parse(&[0xb0, 64, 0]).unwrap())
        .unwrap();
    p.tracks.remove(2);
    client.update(Graph::new(&p, rate).unwrap(), false).unwrap();
    client.input(None).unwrap();
    client.transport(p.cycle.end - 0.01, true, None).unwrap();
    process(&mut rt);
    client.collect();
    client.transport(0., false, None).unwrap();
    client.all_off();
    process(&mut rt);
    client
        .update(Graph::new(&Project::default(), rate).unwrap(), true)
        .unwrap();
    process(&mut rt);
}
