use super::*;
use anyhow::{bail, ensure};

pub(super) const KEYBOARD: [Key; 17] = [
    Key::A,
    Key::W,
    Key::S,
    Key::E,
    Key::D,
    Key::F,
    Key::T,
    Key::G,
    Key::Y,
    Key::H,
    Key::U,
    Key::J,
    Key::K,
    Key::O,
    Key::L,
    Key::P,
    Key::Semicolon,
];
impl Studio {
    pub(super) fn remove(&mut self) {
        if self.locked() {
            return;
        }
        match self.view.focus {
            Focus::Notes => {
                let Some(id) = self.view.clip else {
                    return;
                };
                let selected = self.view.notes.clone();
                if selected.is_empty() {
                    return;
                }
                self.edit("Remove notes", |p| {
                    let notes = p.clip_mut(id)?.notes_mut()?;
                    for i in selected.into_iter().rev() {
                        if i < notes.len() {
                            notes.remove(i);
                        }
                    }
                    Ok(())
                });
                self.view.notes.clear();
            }
            Focus::Clip => {
                let selected = self.view.clips.clone();
                if selected.is_empty() {
                    return;
                }
                self.edit("Remove clips", |p| {
                    for t in &mut p.tracks {
                        t.clips.retain(|c| !selected.contains(&c.id));
                    }
                    Ok(())
                });
                self.view.select_track(self.view.track);
            }
            Focus::Track => {
                let id = self.view.track;
                if id != 0 {
                    self.command("Remove track", Edit::DeleteTrack { track: id });
                    self.view.repair(self.session.project());
                }
            }
        }
    }
    fn collect_selection(&self) -> Option<Clipboard> {
        if self.view.focus == Focus::Notes {
            let c = self.selected()?;
            let items: Vec<_> = self
                .view
                .notes
                .iter()
                .filter_map(|&i| c.notes().get(i).copied())
                .collect();
            if items.is_empty() {
                return None;
            }
            return Some(Clipboard::Notes(items));
        }
        let items: Vec<_> = self
            .view
            .clips
            .iter()
            .filter_map(|&id| Some((self.p().owner(id).ok()?, self.p().clip(id).ok()?.clone())))
            .collect();
        if items.is_empty() {
            None
        } else {
            Some(Clipboard::Clips(items))
        }
    }
    pub(super) fn copy(&mut self, cut: bool) {
        if let Some(items) = self.collect_selection() {
            self.clipboard = Some(items);
            if cut {
                self.remove();
            }
            self.notify(if cut {
                "Cut selection"
            } else {
                "Copied selection"
            });
        }
    }
    pub(super) fn paste(&mut self, duplicate: bool) {
        if duplicate && self.view.focus == Focus::Track {
            let track = self.view.track;
            if track != 0
                && let Some(id) = self.command("Duplicate track", Edit::DuplicateTrack { track })
            {
                self.view.select_track(id);
            }
            return;
        }
        let temporary = if duplicate {
            self.collect_selection()
        } else {
            None
        };
        let Some(items) = (if duplicate {
            temporary.as_ref()
        } else {
            self.clipboard.as_ref()
        }) else {
            return;
        };
        let cursor = self.snap_song(self.beat()).max(0.);
        match items {
            Clipboard::Notes(notes) => {
                let Some(c) = self.selected().filter(|c| c.is_midi()) else {
                    return;
                };
                let id = c.id;
                let origin = notes.iter().map(|n| n.beat).fold(f64::INFINITY, f64::min);
                let end = notes.iter().map(|n| n.end()).fold(0., f64::max);
                let delta = if duplicate {
                    end
                } else {
                    (cursor - c.beat).max(0.) + c.offset()
                } - origin;
                let mut notes = notes.clone();
                for n in &mut notes {
                    n.beat = (n.beat + delta).max(0.);
                }
                let range = self.edit("Paste notes", |p| {
                    let c = p.clip_mut(id)?;
                    let first = c.notes().len();
                    c.length = c.length.max(end + delta - c.offset());
                    c.notes_mut()?.extend(notes);
                    Ok(first..c.notes().len())
                });
                if let Some(range) = range {
                    self.view.notes = range.collect();
                    self.view.focus = Focus::Notes;
                }
            }
            Clipboard::Clips(clips) => {
                let origin = clips
                    .iter()
                    .map(|(_, c)| c.beat)
                    .fold(f64::INFINITY, f64::min);
                let end = clips.iter().map(|(_, c)| c.end()).fold(0., f64::max);
                let offset = (if duplicate { end } else { cursor }) - origin;
                let track = self.view.track;
                let mut items = clips.clone();
                let single = items.len() == 1;
                let ids = self.edit("Paste clips", |p| {
                    let mut ids = vec![];
                    for (from, c) in &mut items {
                        let to = if !duplicate
                            && single
                            && p.track(track).is_ok_and(|t| t.accepts(c.is_midi()))
                        {
                            track
                        } else {
                            *from
                        };
                        c.id = p.id();
                        c.take = None;
                        c.relocate(c.beat + offset, p.timeline());
                        p.track_mut(to)?.clips.push(c.clone());
                        ids.push(c.id);
                    }
                    Ok(ids)
                });
                if let Some(ids) = ids {
                    self.select(ids[0]);
                    self.view.clips = ids.into_iter().collect();
                }
            }
        }
    }
    pub(super) fn split(&mut self, beat: f64) {
        let Some(id) = self.view.clip else {
            return;
        };
        if let Some(next) = self.command("Split clip", Edit::Split { clip: id, beat }) {
            self.select(next);
        }
    }
    pub(super) fn quantize(&mut self) {
        let Some(id) = self.view.clip else {
            return;
        };
        let grid = self.view.grid;
        let strength = self.view.editor.strength;
        let swing = self.view.editor.swing;
        let selected = self.view.notes.clone();
        self.edit("Quantize", |p| {
            let c = p.clip_mut(id)?;
            let before = if selected.is_empty() {
                vec![]
            } else {
                c.notes().to_vec()
            };
            c.quantize(grid, strength, swing)?;
            for (i, n) in before.into_iter().enumerate() {
                if !selected.contains(&i) {
                    c.notes_mut()?[i].beat = n.beat;
                }
            }
            Ok(())
        });
    }
    pub(super) fn cycle_selection(&mut self) {
        let ids = self.view.clips.clone();
        if ids.is_empty() {
            self.flags.cycle = !self.flags.cycle;
            return;
        }
        if let Some(region) = self.edit("Loop selection", |p| {
            let mut r = Region {
                start: MAX_BEAT,
                end: 0.,
            };
            for id in ids {
                let c = p.clip(id)?;
                r.start = r.start.min(c.beat);
                r.end = r.end.max(c.end());
            }
            p.cycle = r;
            Ok(r)
        }) {
            self.flags.cycle = true;
            self.seek(region.start);
        }
    }
    fn nudge(&mut self, horizontal: f64, vertical: i16) {
        if self.view.focus == Focus::Notes && !self.view.notes.is_empty() {
            let ids = self.view.notes.clone();
            let Some(id) = self.view.clip else {
                return;
            };
            self.edit("Nudge notes", |p| {
                let c = p.clip_mut(id)?;
                let offset = c.offset();
                let len = c.length;
                for i in ids {
                    let n = c.notes_mut()?.get_mut(i).context("note no longer exists")?;
                    let key = n.key as i16 + vertical;
                    ensure!((0..=127).contains(&key), "outside MIDI pitch range");
                    n.key = key as u8;
                    n.beat += horizontal;
                    ensure!(n.beat >= offset && n.beat < offset + len, "outside clip");
                }
                Ok(())
            });
        } else if self.view.focus == Focus::Clip && !self.view.clips.is_empty() {
            let ids = self.view.clips.clone();
            self.edit("Nudge clips", |p| {
                for id in ids {
                    let (timeline, c) = p.timed_clip(id)?;
                    c.relocate(c.beat + horizontal, timeline);
                    c.transpose = (c.transpose as i16 + vertical).clamp(-48, 48) as i8;
                }
                Ok(())
            });
        } else if horizontal != 0. {
            self.seek(self.beat() + horizontal);
        }
    }
    pub(super) fn keyboard(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.focused) && self.view.pressed.iter().any(Option::is_some) {
            self.all_off();
        }
        let blocked = self.dialog.is_some()
            || Popup::is_any_open(ctx)
            || ctx.wants_keyboard_input()
            || !ctx.input(|i| i.focused);
        let events = ctx.input(|i| i.events.clone());
        let copy = events.iter().any(|e| matches!(e, Event::Copy));
        let cut = events.iter().any(|e| matches!(e, Event::Cut));
        let paste = events.iter().any(|e| matches!(e, Event::Paste(_)));
        for event in events {
            // A popup can appear between note-on and note-off. Always accept releases.
            if blocked && !matches!(event, Event::Key { pressed: false, .. }) {
                continue;
            }
            let (key, down, repeat, m) = match event {
                Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => (key, pressed, repeat, modifiers),
                Event::Copy => {
                    self.copy(false);
                    continue;
                }
                Event::Cut => {
                    self.copy(true);
                    continue;
                }
                Event::Paste(_) => {
                    self.paste(false);
                    continue;
                }
                _ => continue,
            };
            if !down {
                if let Some(i) = KEYBOARD.iter().position(|k| *k == key)
                    && let Some(k) = self.view.pressed[i].take()
                {
                    self.key(k, 0, true);
                }
                continue;
            }
            if repeat
                && !matches!(
                    key,
                    Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight
                )
            {
                continue;
            }
            if m.command {
                match key {
                    Key::C if !copy => self.copy(false),
                    Key::X if !cut => self.copy(true),
                    Key::V if !paste => self.paste(false),
                    Key::K => {
                        self.all_off();
                        self.view.keyboard = !self.view.keyboard;
                    }
                    Key::Z => self.undo(m.shift),
                    Key::Y => self.undo(true),
                    Key::D if m.shift => self.section(SectionAction::Repeat),
                    Key::D => self.paste(true),
                    Key::A => {
                        if self.view.focus == Focus::Notes {
                            self.view.notes = self
                                .selected()
                                .map(|c| {
                                    let start = c.offset();
                                    let end = start + c.length;
                                    c.notes()
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, n)| n.end() > start && n.beat < end)
                                        .map(|(i, _)| i)
                                        .collect()
                                })
                                .unwrap_or_default();
                        } else {
                            self.view.clips = self
                                .p()
                                .tracks
                                .iter()
                                .flat_map(|t| t.clips.iter().map(|c| c.id))
                                .collect();
                            if let Some(&first) = self.view.clips.first() {
                                self.view.select_clip(self.session.project(), first, true);
                            }
                        }
                    }
                    Key::S => self.save(m.shift),
                    Key::O => self.ask_open(),
                    Key::N => self.ask_new(false),
                    Key::I => self.import_dialog(),
                    Key::B => self.show_media(),
                    Key::E if m.shift => self.show_export(),
                    Key::E => self.split(self.beat()),
                    Key::L => self.cycle_selection(),
                    Key::J => self.consolidate_clips(),
                    Key::F => self.join_dialog(self.view.clips.iter().copied().collect()),
                    Key::G => self.group_tracks(self.view.track),
                    Key::M if m.shift => self.tempo_map(),
                    Key::T => self.new_track(if m.shift { Voice::Keys } else { Voice::Audio }),
                    Key::Comma => self.settings(),
                    Key::Slash => self.find(),
                    _ => (),
                }
                continue;
            }
            if self.view.keyboard {
                if let Some(i) = KEYBOARD.iter().position(|k| *k == key) {
                    let note = self
                        .drum_key(key)
                        .unwrap_or_else(|| ((self.view.octave + 1) as u8 * 12 + i as u8).min(127));
                    self.view.pressed[i] = Some(note);
                    self.key(note, if m.shift { 122 } else { 92 }, true);
                    continue;
                }
                if key == Key::Z || key == Key::X {
                    self.view.octave =
                        (self.view.octave + if key == Key::X { 1 } else { -1 }).clamp(-1, 8);
                    continue;
                }
            }
            match key {
                Key::Space => self.play(),
                Key::Home | Key::Enter => self.stop(true),
                Key::End => self.seek(self.p().end()),
                Key::Escape => {
                    self.session.cancel();
                    self.touch = None;
                    self.view.arrangement.cancel();
                    self.view.editor.cancel();
                    self.view.drums.cancel();
                    self.all_off();
                    self.view.keyboard = false;
                    if self.locked() {
                        self.stop(false);
                    }
                }
                Key::Delete | Key::Backspace => self.remove(),
                Key::ArrowUp | Key::ArrowDown => self.nudge(
                    0.,
                    if m.shift { 12 } else { 1 } * if key == Key::ArrowUp { 1 } else { -1 },
                ),
                Key::ArrowLeft | Key::ArrowRight => {
                    let direction = if key == Key::ArrowLeft { -1. } else { 1. };
                    let delta = if m.shift || self.view.bar_grid {
                        let at = self
                            .view
                            .clip
                            .and_then(|id| self.p().clip(id).ok())
                            .and_then(|c| match self.view.focus {
                                Focus::Clip => Some(c.beat),
                                Focus::Notes => self
                                    .view
                                    .notes
                                    .first()
                                    .and_then(|&i| c.notes().get(i))
                                    .map(|n| c.beat + n.beat - c.offset()),
                                _ => None,
                            })
                            .unwrap_or_else(|| self.beat());
                        self.bar_shift(at, direction)
                    } else {
                        direction * self.view.grid
                    };
                    self.nudge(delta, 0);
                }
                Key::Num1 => self.view.tool = Tool::Select,
                Key::Num2 => self.view.tool = Tool::Draw,
                Key::Num3 => self.view.tool = Tool::Split,
                Key::Num4 => self.view.tool = Tool::Erase,
                Key::B => {
                    self.view.tool = if self.view.tool == Tool::Draw {
                        Tool::Select
                    } else {
                        Tool::Draw
                    }
                }
                Key::Q => self.quantize(),
                Key::T => self.midi_tools(),
                Key::R => self.record(),
                Key::P if m.shift && !self.locked() => {
                    self.punch = if self.punch == Punch::Takes {
                        Punch::Off
                    } else {
                        Punch::Takes
                    };
                    self.notify(if self.punch == Punch::Takes {
                        "Loop takes · R records repeated passes"
                    } else {
                        "Record from playhead"
                    });
                }
                Key::P if !self.locked() => {
                    self.punch = if self.punch == Punch::Off {
                        Punch::Layer
                    } else {
                        Punch::Off
                    };
                    self.notify(if self.punch == Punch::Off {
                        "Record from playhead"
                    } else {
                        "Punch in loop · Layer"
                    });
                }
                Key::L => self.flags.cycle = !self.flags.cycle,
                Key::C => self.flags.click = !self.flags.click,
                Key::K => {
                    self.view.keyboard = true;
                }
                Key::F1 => self.dialog = Some(Dialog::Help),
                Key::M if m.shift => self.toggle_mono(),
                Key::D if m.shift => self.monitor.dim = !self.monitor.dim,
                Key::U if m.shift => self.monitor.mute = !self.monitor.mute,
                Key::M => self.view.pane(Pane::Mixer),
                Key::V => self.view.pane(Pane::Devices),
                Key::E => self.view.pane(Pane::Editor),
                Key::A => {
                    self.view.automation = if self.view.automation.is_some() {
                        None
                    } else {
                        Some(Target::Mix(Lane::Volume))
                    }
                }
                Key::G => self.view.snap = !self.view.snap,
                Key::Tab => self.view.collapsed = !self.view.collapsed,
                Key::Plus | Key::Equals => self.view.arrangement.zoom(0.8, 0.5),
                Key::Minus => self.view.arrangement.zoom(1.25, 0.5),
                _ => (),
            }
        }
    }
    pub(super) fn put_point(
        &mut self,
        track: Id,
        lane: Target,
        beat: f64,
        value: f32,
        old: Option<usize>,
    ) {
        self.drag("Edit automation", |p| {
            let points = lane.points_mut(p, track)?;
            if let Some(i) = old {
                if i >= points.len() {
                    bail!("automation point not found");
                }
                points.remove(i);
            }
            points.retain(|p| (p.beat - beat).abs() > MIN_BEAT);
            points.push(Point { beat, value });
            points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            Ok(())
        });
    }
}
