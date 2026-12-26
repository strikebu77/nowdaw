//! An editable sound check. Every waveform is rendered by the workstation's
//! own drum or synth voice. No bundled recordings or external samples.
use crate::{
    dsp::{Graph, SILENCE, beat_frame},
    *,
};

fn note(beat: f64, key: u8, length: f64, velocity: u8) -> Note {
    Note {
        beat,
        key,
        length,
        velocity,
    }
}
fn instrument(
    p: &mut Project,
    name: &str,
    voice: Voice,
    level: f32,
    pan: f32,
    sends: [f32; 2],
) -> Id {
    let id = p.add_track(name, voice);
    let t = p.track_mut(id).unwrap();
    t.volume_db = level;
    t.pan = pan;
    t.sends = sends;
    id
}
fn pattern(p: &mut Project, track: Id, name: &str, bar: u8, bars: u8, notes: Vec<Note>) {
    let id = p.id();
    let clip = Clip::midi(id, name.into(), bar as f64 * 4., bars as f64 * 4., notes);
    p.track_mut(track).unwrap().clips.push(clip);
}
fn print_voice(p: &mut Project, name: &str, voice: Voice, bars: u8, notes: Vec<Note>) -> Id {
    let mut source = Project {
        bpm: p.bpm,
        ..Project::default()
    };
    let t = instrument(&mut source, name, voice, -1., 0., [0.; 2]);
    pattern(&mut source, t, name, 0, bars, notes);
    let mut out = vec![SILENCE; beat_frame(source.end(), p.bpm, 24000) as usize];
    Graph::new(&source, 24000).unwrap().render(0, &mut out);
    p.add_sample(Sample::new(name.into(), 24000, out).unwrap())
}
fn drums(bars: u8, variation: u8) -> Vec<Note> {
    let mut notes = vec![];
    for bar in 0..bars {
        let at = 4. * bar as f64;
        for i in 0..4 {
            let beat = at + i as f64;
            if i == 0 || i == 2 || (i == 3 && variation > 0 && bar % 2 == 1) {
                notes.push(note(beat, 36, 0.64, if i == 0 { 118 } else { 107 }));
            }
            if i % 2 == 1 {
                notes.push(note(beat + 0.016, 38, 0.5, 97));
                notes.push(note(beat + 0.052, 39, 0.4, 74));
            }
            if variation > 0 {
                notes.push(note(beat + 0.51, 42, 0.18, 65 + bar * 3));
                if i == 1 || i == 2 {
                    notes.push(note(beat + 0.778, 42, 0.12, 35));
                }
            }
        }
        if variation > 0 {
            notes.push(note(at + 1.53, 36, 0.31, 84));
            if bar % 2 == 0 {
                notes.push(note(at + 2.76, 36, 0.37, 93));
            }
        }
        if variation == 2 && bar == bars - 1 {
            for i in 0..5 {
                notes.push(note(
                    at + 2.75 + i as f64 * 0.25,
                    if i == 3 { 43 } else { 38 },
                    0.21,
                    52 + 12 * i,
                ));
            }
        }
    }
    notes
}
fn clicks() -> Vec<Note> {
    let mut v = vec![];
    for i in 0..32 {
        if i % 8 == 6 {
            continue;
        }
        v.push(note(
            i as f64 * 0.25 + if i % 2 == 1 { 0.033 } else { 0. },
            if i % 8 == 3 { 46 } else { 42 },
            0.2,
            [53, 28, 85, 42, 56, 30, 67, 48][i % 8],
        ));
        if i % 8 == 5 {
            v.push(note(i as f64 * 0.25, 37, 0.21, 86));
        }
    }
    v
}
pub fn starter() -> Project {
    let mut p = Project {
        name: "Night Bloom".into(),
        bpm: 112.,
        cycle: Region {
            start: 0.,
            end: 64.,
        },
        ..Project::default()
    };
    for (bar, title) in [(0, "Intro"), (4, "Verse"), (12, "Chorus"), (20, "Outro")] {
        p.markers.push(Marker {
            beat: bar as f64 * 4.,
            name: title.into(),
        });
    }
    let kit = instrument(&mut p, "Drums", Voice::Audio, -7., 0., [0.07, 0.]);
    let bass = instrument(&mut p, "Sub Bass", Voice::Bass, -10., 0., [0., 0.]);
    let keys = instrument(
        &mut p,
        "Electric Keys",
        Voice::Keys,
        -10.,
        -0.09,
        [0.27, 0.06],
    );
    let pad = instrument(&mut p, "Warm Pad", Voice::Pad, -12., 0.16, [0.41, 0.]);
    let arp = instrument(&mut p, "Pluck", Voice::Pluck, -13., 0.23, [0.2, 0.33]);
    let top = instrument(
        &mut p,
        "Percussion",
        Voice::Audio,
        -11.,
        -0.21,
        [0.18, 0.04],
    );
    let sweep = instrument(&mut p, "Reverse FX", Voice::Audio, -13., 0.06, [0.47, 0.15]);
    let basic = print_voice(&mut p, "Kick & Snare", Voice::Drums, 4, drums(4, 0));
    let full = print_voice(&mut p, "Main Groove", Voice::Drums, 4, drums(4, 1));
    let fill = print_voice(&mut p, "Drum Fill", Voice::Drums, 2, drums(2, 2));
    let shaker = print_voice(&mut p, "Hi-Hat Loop", Voice::Drums, 2, clicks());
    let crash = print_voice(
        &mut p,
        "Swell",
        Voice::Drums,
        1,
        vec![
            note(0., 49, 3.8, 120),
            note(0.13, 57, 3.8, 100),
            note(0.33, 46, 3.4, 110),
        ],
    );
    for (bar, id) in [
        (0, basic),
        (4, full),
        (8, basic),
        (12, full),
        (16, full),
        (20, fill),
    ] {
        p.add_audio(kit, bar as f64 * 4., id).unwrap();
    }
    for bar in [2, 6, 8, 10, 12, 14, 16, 18] {
        p.add_audio(top, bar as f64 * 4., shaker).unwrap();
    }
    for bar in [3, 11, 15, 19] {
        let id = p.add_audio(sweep, bar as f64 * 4., crash).unwrap();
        let bpm = p.bpm;
        let c = p.clip_mut(id).unwrap();
        c.reverse(bpm).unwrap();
        c.fades[1] = 0.08;
    }
    // A voicing exercise with a steady bass pulse and an independent broken chord.
    let chords = [
        [57, 60, 64, 67],
        [53, 57, 60, 64],
        [55, 59, 62, 69],
        [52, 55, 59, 62],
    ];
    for section in 0..6 {
        let mut voicing = vec![];
        let mut lows = vec![];
        let mut air = vec![];
        let mut high = vec![];
        for j in 0..4 {
            let chord = chords[(j + if section == 3 || section == 4 { 1 } else { 0 }) % 4];
            let at = j as f64 * 4.;
            for (i, key) in chord.into_iter().enumerate() {
                voicing.push(note(
                    at,
                    key,
                    if j % 2 == 0 { 1.37 } else { 1.88 },
                    [87, 73, 80, 74][i],
                ));
                voicing.push(note(
                    at + if j % 2 == 0 { 1.5 } else { 2.25 },
                    key,
                    if j % 2 == 0 { 0.68 } else { 1.28 },
                    [68, 54, 67, 71][i],
                ));
                if j % 2 == 0 {
                    voicing.push(note(at + 2.75, key, 0.94, [73, 66, 79, 63][i]));
                }
                air.push(note(at, key + 12, 3.96, 68));
            }
            let root = chord[0] - 24;
            for (delta, k, len, v) in [
                (0., root, 1.3, 103),
                (1.5, root + 12, 0.41, 72),
                (2., root, 0.63, 94),
                (2.75, root, 0.38, 88),
                (3.5, root + 7, 0.35, 71),
            ] {
                lows.push(note(at + delta, k, len, v));
            }
            for (i, index) in [0, 2, 1, 3, 2, 1, 0, 2].into_iter().enumerate() {
                if i == 4 && j % 2 == 1 {
                    continue;
                }
                high.push(note(
                    at + i as f64 * 0.5,
                    chord[index] + 12,
                    0.3,
                    [75, 54, 67, 85, 71, 58, 77, 65][i],
                ));
            }
        }
        let bar = section * 4;
        pattern(
            &mut p,
            keys,
            if (3..=4).contains(&section) {
                "Open Chords"
            } else {
                "Glass Chords"
            },
            bar,
            4,
            voicing,
        );
        if section != 0 && section != 5 {
            pattern(
                &mut p,
                bass,
                if section < 3 {
                    "Bassline A"
                } else {
                    "Bassline B"
                },
                bar,
                4,
                lows,
            );
        }
        if section != 1 {
            pattern(&mut p, pad, "Soft Layers", bar, 4, air);
        }
        if matches!(section, 1 | 3 | 4) {
            pattern(&mut p, arp, "Broken Chords", bar, 4, high);
        }
    }
    for (track, kind) in [
        (kit, FxKind::Compressor),
        (bass, FxKind::Drive),
        (keys, FxKind::Equalizer),
        (keys, FxKind::Chorus),
        (pad, FxKind::Filter),
    ] {
        let id = p.id();
        p.track_mut(track)
            .unwrap()
            .effects
            .push(Effect::new(id, kind));
    }
    p.track_mut(pad).unwrap().automation[0] = vec![
        Point {
            beat: 0.,
            value: -22.,
        },
        Point {
            beat: 12.,
            value: -12.,
        },
        Point {
            beat: 80.,
            value: -12.,
        },
        Point {
            beat: 96.,
            value: -45.,
        },
    ];
    p
}
