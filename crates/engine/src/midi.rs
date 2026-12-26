//! Standard MIDI files. Beats stay musical when importing into an existing session.
use crate::*;
use anyhow::{Result, bail, ensure};
use midly::{
    Format, Header, MetaMessage as Meta, MidiMessage as Msg, Smf, Timing, TrackEvent,
    TrackEventKind as Event,
};
use std::collections::{BTreeMap, VecDeque};

pub fn import(p: &mut Project, name: &str, data: &[u8], start: f64) -> Result<Vec<Id>> {
    let smf = Smf::parse(data)?;
    let Timing::Metrical(ppq) = smf.header.timing else {
        bail!("SMPTE timecode MIDI files are unsupported")
    };
    ensure!(ppq.as_int() != 0, "zero MIDI timebase");
    ensure!(
        smf.header.format != Format::Sequential,
        "format 2 MIDI files contain independent songs"
    );
    let ticks = ppq.as_int() as f64;
    let mut ids = vec![];
    if p.end() == 0. {
        let mut tempo = BTreeMap::new();
        let mut signatures = BTreeMap::new();
        for track in &smf.tracks {
            let mut tick = 0u64;
            for e in track {
                tick += e.delta.as_int() as u64;
                if let Event::Meta(Meta::TimeSignature(beats, d, _, _)) = e.kind
                    && d <= 5
                    && (1..=32).contains(&beats)
                {
                    signatures.insert(
                        tick,
                        Meter {
                            beats,
                            unit: 1 << d,
                        },
                    );
                    ensure!(signatures.len() <= 16385, "too many MIDI time signatures");
                }
                if let Event::Meta(Meta::Tempo(us)) = e.kind
                    && us.as_int() != 0
                {
                    tempo.insert(tick, (60_000_000. / us.as_int() as f64).clamp(20., 400.));
                    ensure!(tempo.len() <= 16385, "too many MIDI tempo events");
                }
            }
        }
        if !tempo.is_empty() {
            let bpm = tempo.remove(&0).unwrap_or(p.bpm);
            let points = tempo
                .into_iter()
                .map(|(at, bpm)| TempoPoint {
                    beat: start + at as f64 / ticks,
                    bpm,
                })
                .collect::<Vec<_>>();
            p.set_tempo(bpm, points.try_into()?)?;
        }
        if !signatures.is_empty() {
            p.meter = signatures.remove(&0).unwrap_or(p.meter);
            p.meter_changes = signatures
                .into_iter()
                .map(|(at, meter)| MeterPoint {
                    beat: start + at as f64 / ticks,
                    meter,
                })
                .collect::<Vec<_>>()
                .try_into()?;
        }
        for event in smf
            .tracks
            .iter()
            .flat_map(|t| t.iter().take_while(|e| e.delta.as_int() == 0))
        {
            if let Event::Meta(Meta::KeySignature(fifths, minor)) = event.kind
                && (-7..=7).contains(&fifths)
            {
                p.key = Some(MusicalKey::from_midi(fifths, minor));
            }
        }
    }
    for track in smf.tracks {
        let mut title = stem(name);
        let mut time = 0u64;
        let mut held = BTreeMap::<(u8, u8), VecDeque<(u64, u8)>>::new();
        let mut pedal = [false; 16];
        let mut sustained = BTreeMap::<(u8, u8), (u64, u8)>::new();
        let mut parts = BTreeMap::<u8, Vec<Note>>::new();
        let mut controls = BTreeMap::<u8, Vec<ControlChange>>::new();
        let mut push = |channel, key, at: u64, velocity, end: u64| {
            parts.entry(channel).or_default().push(Note {
                key,
                velocity,
                beat: at as f64 / ticks,
                length: ((end - at) as f64 / ticks).max(MIN_BEAT),
            });
        };
        for e in track {
            time += e.delta.as_int() as u64;
            match e.kind {
                Event::Meta(Meta::TrackName(bytes)) => {
                    let s = String::from_utf8_lossy(bytes);
                    if !s.trim().is_empty() {
                        title = s.trim().chars().take(128).collect();
                    }
                }
                Event::Meta(Meta::Marker(bytes)) => {
                    let s = String::from_utf8_lossy(bytes);
                    if !s.trim().is_empty() {
                        p.markers.push(Marker {
                            beat: start + time as f64 / ticks,
                            name: s.trim().chars().take(128).collect(),
                        });
                    }
                }
                Event::Midi { channel, message } => {
                    let ch = channel.as_int();
                    let mut controller_event = |controller, value| {
                        controls.entry(ch).or_default().push(ControlChange {
                            beat: time as f64 / ticks,
                            controller,
                            value,
                        });
                    };
                    match message {
                        Msg::PitchBend { bend } => {
                            controller_event(Controller::PitchBend, bend.as_int())
                        }
                        Msg::Controller { controller, value } if controller.as_int() == 1 => {
                            controller_event(Controller::Modulation, value.as_int() as i16)
                        }
                        Msg::Controller { controller, value } if controller.as_int() == 11 => {
                            controller_event(Controller::Expression, value.as_int() as i16)
                        }
                        Msg::NoteOn { key, vel } if vel.as_int() > 0 => {
                            if let Some((at, v)) = sustained.remove(&(ch, key.as_int())) {
                                push(ch, key.as_int(), at, v, time);
                            }
                            held.entry((ch, key.as_int()))
                                .or_default()
                                .push_back((time, vel.as_int()));
                        }
                        Msg::NoteOn { key, .. } | Msg::NoteOff { key, .. } => {
                            if let Some((at, v)) = held
                                .get_mut(&(ch, key.as_int()))
                                .and_then(VecDeque::pop_front)
                            {
                                if pedal[ch as usize] {
                                    if let Some((old, velocity)) =
                                        sustained.insert((ch, key.as_int()), (at, v))
                                    {
                                        push(ch, key.as_int(), old, velocity, time);
                                    }
                                } else {
                                    push(ch, key.as_int(), at, v, time);
                                }
                            }
                        }
                        Msg::Controller { controller, value }
                            if controller.as_int() == 64 && value.as_int() >= 64 =>
                        {
                            pedal[ch as usize] = true
                        }
                        Msg::Controller { controller, .. }
                            if matches!(controller.as_int(), 64 | 120 | 121 | 123) =>
                        {
                            if controller.as_int() == 121 {
                                for c in Controller::ALL {
                                    controller_event(c, c.initial());
                                }
                            }
                            pedal[ch as usize] = false;
                            sustained.retain(|&(channel, key), &mut (at, v)| {
                                if channel != ch {
                                    return true;
                                }
                                push(ch, key, at, v, time);
                                false
                            });
                            if matches!(controller.as_int(), 120 | 123) {
                                for (&(channel, key), active) in &mut held {
                                    if channel == ch {
                                        for (at, v) in active.drain(..) {
                                            push(ch, key, at, v, time);
                                        }
                                    }
                                }
                            }
                        }
                        _ => (),
                    }
                }
                _ => (),
            }
        }
        for ((ch, key), (at, v)) in sustained {
            push(ch, key, at, v, time);
        }
        for ((ch, key), notes) in held {
            for (at, v) in notes {
                push(ch, key, at, v, time);
            }
        }
        let multi = parts.len() > 1;
        for (ch, mut notes) in parts {
            ensure!(p.tracks.len() < MAX_TRACKS, "too many MIDI tracks");
            notes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let end = notes
                .iter()
                .map(|n| n.end())
                .fold(time as f64 / ticks, f64::max);
            let length = if p.meter_changes.is_empty() {
                (end / p.bar()).ceil().max(1.) * p.bar()
            } else {
                let bars = p.bars();
                let stop = (bars.number(start + end) - 1e-10)
                    .ceil()
                    .max(bars.number(start).floor() + 1.);
                (bars.beat(stop) - start).max(end).max(MIN_BEAT)
            };
            let name = if multi {
                format!("{title} · {}", ch + 1)
            } else {
                title.clone()
            };
            let t = p.add_track(&name, if ch == 9 { Voice::Drums } else { Voice::Keys });
            let id = p.id();
            let mut clip = Clip::midi(id, name, start, length, notes);
            clip.set_controllers(controls.remove(&ch).unwrap_or_default())?;
            p.track_mut(t)?.clips.push(clip);
            ids.push(id);
        }
    }
    ensure!(!ids.is_empty(), "no MIDI notes found");
    Ok(ids)
}

const PPQ: u16 = 960;
fn ticks(beat: f64) -> u64 {
    (beat * PPQ as f64).round() as u64
}
fn events(mut list: Vec<(u64, Event<'_>)>) -> Result<Vec<TrackEvent<'_>>> {
    list.sort_by_key(|(t, e)| {
        (
            *t,
            matches!(
                e,
                Event::Midi {
                    message: Msg::NoteOn { .. },
                    ..
                }
            ),
        )
    });
    let mut last = 0;
    let mut result = Vec::with_capacity(list.len() + 1);
    for (time, kind) in list {
        ensure!(time - last < 1 << 28, "MIDI event gap too large");
        result.push(TrackEvent {
            delta: ((time - last) as u32).into(),
            kind,
        });
        last = time;
    }
    result.push(TrackEvent {
        delta: 0.into(),
        kind: Event::Meta(Meta::EndOfTrack),
    });
    Ok(result)
}
/// Clip fragments retain their untrimmed source notes. Join only pieces of
/// the same performance across a cut, keeping stacked unisons independent.
/// Plugins and SMF export both need one note-off per physical note-on.
pub(crate) struct Span {
    pub start: f64,
    pub end: f64,
    pub key: u8,
    pub velocity: u8,
}
pub(crate) fn played_notes(track: &Track, apply_gain: bool) -> Vec<Span> {
    use std::collections::HashMap;
    let mut clips: Vec<_> = track.clips.iter().filter(|c| !c.muted).collect();
    clips.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    let mut spans: Vec<Span> = Vec::new();
    let mut waiting = HashMap::<_, Vec<usize>>::new();
    // Beat arithmetic on two trimmed regions can differ by a few ULPs.
    let stamp = |b: f64| (b * 1.0e8).round() as i64;
    for c in clips {
        let gain = if apply_gain { dsp::db(c.gain_db) } else { 1. };
        let base = c.beat - c.offset();
        for n in c.notes() {
            let origin = base + n.beat;
            let release = base + n.end();
            let start = origin.max(c.beat);
            let end = release.min(c.end());
            let key = (n.key as i16 + c.transpose as i16).clamp(0, 127) as u8;
            let velocity = (n.velocity as f32 * gain).round().clamp(0., 127.) as u8;
            if end <= start || velocity == 0 {
                continue;
            }
            let identity = (stamp(origin), stamp(release), key, velocity);
            let index = if start > origin
                && let Some(i) = waiting
                    .get_mut(&(identity, stamp(start)))
                    .and_then(Vec::pop)
            {
                spans[i].end = end;
                i
            } else {
                spans.push(Span {
                    start,
                    end,
                    key,
                    velocity,
                });
                spans.len() - 1
            };
            if end < release {
                waiting
                    .entry((identity, stamp(end)))
                    .or_default()
                    .push(index);
            }
        }
    }
    spans
}
pub fn export(p: &Project) -> Result<Vec<u8>> {
    p.validate()?;
    let mut smf = Smf::new(Header::new(Format::Parallel, Timing::Metrical(PPQ.into())));
    let mut meta = vec![
        (0, Event::Meta(Meta::TrackName(p.name.as_bytes()))),
        (
            0,
            Event::Meta(Meta::Tempo(((60_000_000. / p.bpm).round() as u32).into())),
        ),
        (
            0,
            Event::Meta(Meta::TimeSignature(
                p.meter.beats,
                p.meter.unit.ilog2() as u8,
                24,
                8,
            )),
        ),
    ];
    if let Some((fifths, minor)) = p.key.and_then(MusicalKey::midi) {
        meta.push((0, Event::Meta(Meta::KeySignature(fifths, minor))));
    }
    for point in p.tempo_changes.points() {
        meta.push((
            ticks(point.beat),
            Event::Meta(Meta::Tempo(
                ((60_000_000. / point.bpm).round() as u32).into(),
            )),
        ));
    }
    for point in p.meter_changes.points() {
        meta.push((
            ticks(point.beat),
            Event::Meta(Meta::TimeSignature(
                point.meter.beats,
                point.meter.unit.ilog2() as u8,
                24,
                8,
            )),
        ));
    }
    for m in &p.markers {
        meta.push((ticks(m.beat), Event::Meta(Meta::Marker(m.name.as_bytes()))));
    }
    smf.tracks.push(events(meta)?);
    let mut channel = 0u8;
    for t in p.tracks.iter().filter(|t| t.is_instrument()) {
        let ch = if t.instrument.voice == Voice::Drums {
            9
        } else {
            let ch = channel;
            channel = (channel + 1) % 16;
            if channel == 9 {
                channel += 1;
            }
            ch
        };
        let mut list = vec![(0, Event::Meta(Meta::TrackName(t.name.as_bytes())))];
        for event in played_controllers(t) {
            let message = match event.controller {
                Controller::PitchBend => Msg::PitchBend {
                    bend: midly::PitchBend::from_int(event.value),
                },
                controller => {
                    let [_, cc, v] = controller.bytes(event.value);
                    Msg::Controller {
                        controller: cc.into(),
                        value: v.into(),
                    }
                }
            };
            list.push((
                ticks(event.beat),
                Event::Midi {
                    channel: ch.into(),
                    message,
                },
            ));
        }
        for n in played_notes(t, false) {
            let at = ticks(n.start);
            let key = n.key.into();
            for (time, message) in [
                (
                    at,
                    Msg::NoteOn {
                        key,
                        vel: n.velocity.into(),
                    },
                ),
                (
                    ticks(n.end).max(at + 1),
                    Msg::NoteOff { key, vel: 0.into() },
                ),
            ] {
                list.push((
                    time,
                    Event::Midi {
                        channel: ch.into(),
                        message,
                    },
                ));
            }
        }
        if list.len() > 1 {
            smf.tracks.push(events(list)?);
        }
    }
    ensure!(smf.tracks.len() > 1, "no MIDI notes to export");
    let mut out = vec![];
    smf.write_std(&mut out)?;
    Ok(out)
}
