#[cfg(not(target_arch = "wasm32"))]
mod agent;
mod arrange;
mod automation;
use automation::Target;
mod controls;
mod crossfade;
mod devices;
mod dialogs;
mod drums;
mod editor;
mod files;
mod find;
mod guides;
mod media;
mod mixer;
mod monitor;
mod preferences;
mod routing;
#[cfg(all(feature = "screenshot", not(target_arch = "wasm32")))]
mod screenshot;
mod takes;
use preferences::Preferences;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
mod theme;
mod toolbar;

use crate::audio::{Audio, Flags, ListenMode, Monitor, Settings, Take};
use anyhow::{Context as _, Result};
use arrange::Arrangement;
use dialogs::Dialog;
use editor::Editor;
use eframe::egui::{self, Frame as UiFrame, *};
pub(crate) use files::Files;
#[cfg(target_arch = "wasm32")]
use nowdaw_engine::dsp::Graph;
use nowdaw_engine::{Frame as AudioFrame, Id};
use nowdaw_engine::{dsp::Bounce, *};
use std::collections::BTreeSet;
use std::time::Duration;
use theme::*;
use web_time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Pane {
    #[default]
    Editor,
    Mixer,
    Devices,
    Takes,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Punch {
    #[default]
    Off,
    Layer,
    Replace,
    Takes,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tool {
    #[default]
    Select,
    Draw,
    Split,
    Erase,
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Focus {
    Track,
    #[default]
    Clip,
    Notes,
}

struct View {
    track: Id,
    clip: Option<Id>,
    clips: BTreeSet<Id>,
    notes: BTreeSet<usize>,
    focus: Focus,
    pane: Pane,
    tool: Tool,
    collapsed: bool,
    bottom_height: f32,
    grid: f64,
    bar_grid: bool,
    snap: bool,
    arrangement: Arrangement,
    editor: Editor,
    drums: drums::Steps,
    take_set: Option<Id>,
    take_drag: Option<(Id, f32)>,
    master: bool,
    reveal_mixer: Option<Id>,
    fx_index: usize,
    keyboard: bool,
    octave: i8,
    pressed: [Option<u8>; 17],
    automation: Option<Target>,
    touch_write: bool,
    follow: bool,
}
impl View {
    fn new(p: &Project) -> Self {
        let selected = p
            .tracks
            .iter()
            .find(|t| t.instrument.voice == Voice::Keys)
            .or_else(|| p.tracks.first());
        let clip = selected.and_then(|t| t.clips.first()).map(|c| c.id);
        let mut v = Self {
            track: selected.map_or(0, |t| t.id),
            clip,
            clips: clip.into_iter().collect(),
            notes: BTreeSet::new(),
            focus: if clip.is_some() {
                Focus::Clip
            } else {
                Focus::Track
            },
            pane: Pane::Editor,
            tool: Tool::Select,
            collapsed: false,
            bottom_height: 0.,
            grid: 0.25,
            bar_grid: false,
            snap: true,
            arrangement: Arrangement::default(),
            editor: Editor::default(),
            drums: Default::default(),
            take_set: None,
            take_drag: None,
            master: false,
            reveal_mixer: None,
            fx_index: 0,
            keyboard: false,
            octave: 4,
            pressed: [None; 17],
            automation: None,
            touch_write: false,
            follow: true,
        };
        v.editor.fit(clip.and_then(|id| p.clip(id).ok()));
        v
    }
    fn repair(&mut self, p: &Project) {
        if let Some(target @ Target::Insert { .. }) = self.automation
            && target.points(p, self.track).is_err()
        {
            self.automation = None;
        }
        self.clips.retain(|id| p.clip(*id).is_ok());
        if let Some(c) = self.clip
            && let Ok(track) = p.owner(c)
        {
            self.track = track;
            if let Ok(clip) = p.clip(c) {
                self.notes.retain(|n| *n < clip.notes().len());
            }
        } else {
            self.clip = None;
            self.notes.clear();
            if p.track(self.track).is_err() {
                self.track = p.tracks.first().map_or(0, |t| t.id);
            }
            self.focus = Focus::Track;
        }
    }
    fn select_track(&mut self, id: Id) {
        if self.track != id {
            self.fx_index = 0;
            self.take_set = None;
        }
        self.track = id;
        self.master = false;
        self.clip = None;
        self.clips.clear();
        self.notes.clear();
        self.focus = Focus::Track;
    }
    fn select_clip(&mut self, p: &Project, id: Id, extend: bool) {
        let Ok(track) = p.owner(id) else {
            return;
        };
        let same = self.clip == Some(id);
        if !extend {
            self.clips.clear();
        }
        if self.track != track {
            self.fx_index = 0;
        }
        self.track = track;
        self.master = false;
        self.clip = Some(id);
        self.clips.insert(id);
        self.focus = Focus::Clip;
        self.notes.clear();
        if !same {
            self.take_set = None;
            self.editor.fit(p.clip(id).ok());
            self.drums.reset();
        }
    }
    fn pane(&mut self, pane: Pane) {
        if pane == Pane::Mixer && !self.master {
            self.reveal_mixer = Some(self.track);
        }
        self.pane = pane;
        self.collapsed = false;
    }
    fn snap(&self, value: f64) -> f64 {
        if self.snap {
            (value / self.grid).round() * self.grid
        } else {
            value
        }
    }
}
enum Clipboard {
    Clips(Vec<(Id, Clip)>),
    Notes(Vec<Note>),
}
struct Notice {
    message: String,
    when: Instant,
    error: bool,
}

pub struct Studio {
    session: Session,
    audio: Audio,
    #[cfg(not(target_arch = "wasm32"))]
    rack: crate::plugins::Rack,
    #[cfg(not(target_arch = "wasm32"))]
    live: Option<crate::agent::Live>,
    files: Files,
    view: View,
    dialog: Option<Dialog>,
    notice: Option<Notice>,
    clipboard: Option<Clipboard>,
    installed: u64,
    reload: bool,
    replace: bool,
    flags: Flags,
    monitor: Monitor,
    peaks: [AudioFrame; MAX_TRACKS + 1],
    input_peaks: [AudioFrame; MAX_INPUT_PAIRS],
    take: Option<Take>,
    #[cfg(not(target_arch = "wasm32"))]
    journal: crate::audio::journal::Journal,
    touch: Option<mixer::Touch>,
    waiting_input: bool,
    count_in: bool,
    punch: Punch,
    quantize_record: bool,
    latency_ms: u32,
    #[cfg(target_arch = "wasm32")]
    web_autosave: bool,
    held: [bool; 128],
    hardware_keys: [u32; 128],
    pointer_key: Option<u8>,
    audition: Option<(u8, Instant)>,
    last_tick: Instant,
    export: Bounce,
    toolbar_height: f32,
    header_width: f32,
    hint: String,
    allow_quit: bool,
}
impl Studio {
    pub(crate) fn new(
        ctx: &egui::Context,
        session: Session,
        files: Files,
        #[cfg(not(target_arch = "wasm32"))] agent: Option<crate::agent::Agent>,
    ) -> Self {
        install(ctx);
        let p = session.project();
        let prefs = Preferences::load();
        #[cfg(test)]
        let (audio, notice) = (Audio::silent(p, "Test output".to_string()), None);
        #[cfg(not(test))]
        let (audio, notice) = prefs.open(p);
        let view = View::new(p);
        let installed = session.revision();
        Self {
            session,
            audio,
            files,
            view,
            installed,
            #[cfg(not(target_arch = "wasm32"))]
            rack: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            live: agent.map(|a| crate::agent::Live::start(a, ctx.clone())),
            dialog: None,
            notice,
            clipboard: None,
            reload: true,
            replace: true,
            flags: Flags::default(),
            monitor: Monitor {
                level_db: prefs.monitor_db,
                ..Default::default()
            },
            peaks: [[0.; 2]; MAX_TRACKS + 1],
            input_peaks: [[0.; 2]; MAX_INPUT_PAIRS],
            take: None,
            #[cfg(not(target_arch = "wasm32"))]
            journal: crate::audio::journal::Journal::new(
                if cfg!(test) {
                    None
                } else {
                    crate::storage::data_path("Recording.take")
                },
                prefs.recording_backup,
            ),
            touch: None,
            waiting_input: false,
            count_in: prefs.count_in,
            punch: Punch::Off,
            quantize_record: prefs.quantize,
            latency_ms: prefs.latency_ms,
            #[cfg(target_arch = "wasm32")]
            web_autosave: prefs.web_autosave,
            held: [false; 128],
            hardware_keys: [0; 128],
            pointer_key: None,
            audition: None,
            last_tick: Instant::now(),
            export: Bounce::default(),
            toolbar_height: 64.,
            header_width: 244.,
            hint: String::new(),
            allow_quit: false,
        }
    }
    fn p(&self) -> &Project {
        self.session.project()
    }
    fn beat(&self) -> f64 {
        self.audio.client.beat()
    }
    fn playing(&self) -> bool {
        self.audio.client.playing()
    }
    fn selected(&self) -> Option<&Clip> {
        self.view.clip.and_then(|id| self.p().clip(id).ok())
    }
    fn color(&self) -> Color32 {
        self.p()
            .track(self.view.track)
            .map_or(MINT, |t| CATALOG[t.color])
    }
    fn locked(&self) -> bool {
        self.take.is_some() || self.waiting_input
    }
    fn notify(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice {
            message: message.into(),
            when: Instant::now(),
            error: false,
        });
    }
    fn error(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice {
            message: message.into(),
            when: Instant::now(),
            error: true,
        });
    }
    fn check<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.error(format!("{e:#}"));
                None
            }
        }
    }
    fn edit<T>(&mut self, name: &str, op: impl FnOnce(&mut Project) -> Result<T>) -> Option<T> {
        if self.locked() {
            self.notify("Stop recording to edit the arrangement");
            return None;
        }
        let result = self.session.edit(name, op);
        self.check(result)
    }
    fn command(&mut self, label: &str, op: Edit) -> Option<Id> {
        self.edit(label, |p| op.apply(p)).flatten()
    }
    fn drag(&mut self, label: &str, op: impl FnOnce(&mut Project) -> Result<()>) {
        if self.locked() {
            return;
        }
        if !self.session.in_gesture() {
            self.session.begin(label);
        }
        let result = self.session.preview(op);
        self.check(result);
    }
    fn undo(&mut self, redo: bool) {
        if self.locked() {
            return;
        }
        let label = if redo {
            self.session.redo_label()
        } else {
            self.session.undo_label()
        }
        .map(str::to_string);
        if let Some(label) = label {
            if redo {
                self.session.redo();
            } else {
                self.session.undo();
            }
            self.view.repair(self.session.project());
            self.notify(format!("{} · {label}", if redo { "Redo" } else { "Undo" }));
        }
    }
    fn select(&mut self, id: Id) {
        self.view.select_clip(self.session.project(), id, false);
    }
    fn new_track(&mut self, voice: Voice) {
        let name = voice.label().to_string();
        if let Some(id) = self.edit("Add track", |p| Ok(p.add_track(name, voice))) {
            self.view.select_track(id);
            self.view.arrangement.scroll_to = id;
            if voice == Voice::Bus {
                self.open_routing(id);
            } else if voice != Voice::Audio {
                self.view.pane(Pane::Devices);
            }
        }
    }
    fn new_midi(&mut self, track: Id, beat: f64, length: f64) -> Option<Id> {
        let name = self.p().track(track).ok()?.name.clone();
        let id = self.command(
            "Create MIDI clip",
            Edit::Midi {
                track,
                beat,
                length,
                name,
                notes: vec![],
            },
        )?;
        self.select(id);
        self.view.pane(Pane::Editor);
        Some(id)
    }
    fn seek(&mut self, beat: f64) {
        if self.locked() {
            return;
        }
        let result = self
            .audio
            .client
            .transport(beat.clamp(0., MAX_BEAT), self.playing(), None);
        self.check(result);
    }
    fn play(&mut self) {
        if self.locked() {
            self.stop(false);
            return;
        }
        self.audio.resume();
        let active = self.playing();
        let mut beat = self.beat().max(0.);
        if !active
            && (beat >= self.p().end() + self.bar_shift(self.p().end(), 1.)
                || (self.flags.cycle && beat >= self.p().cycle.end))
        {
            beat = if self.flags.cycle {
                self.p().cycle.start
            } else {
                0.
            };
        }
        let result = self.audio.client.transport(beat, !active, None);
        self.check(result);
    }
    fn stop(&mut self, rewind: bool) {
        let position = self.beat().max(0.);
        if self.waiting_input {
            self.waiting_input = false;
            if !self.flags.monitor {
                let _ = self.audio.set_input(false);
            }
        }
        if let Some(take) = &mut self.take
            && take.stop.is_none()
        {
            take.stop(if take.repeats.is_some() {
                self.audio.client.record_beat()
            } else {
                position
            });
        }
        let result = self
            .audio
            .client
            .transport(if rewind { 0. } else { position }, false, None);
        self.check(result);
        self.all_off();
        if rewind {
            self.view.arrangement.start = 0.;
        }
    }
    fn record(&mut self) {
        if self.locked() {
            self.stop(false);
            return;
        }
        self.audio.resume();
        if !self.p().tracks.iter().any(|t| t.armed) {
            let t = self.view.track;
            if self.p().track(t).is_ok_and(Track::is_bus) {
                self.notify("Arm an audio or instrument track to record into this bus");
                return;
            }
            if self
                .edit("Arm track", |p| {
                    let id = if t == 0 {
                        p.add_track("Audio", Voice::Audio)
                    } else {
                        t
                    };
                    p.track_mut(id)?.armed = true;
                    Ok(())
                })
                .is_none()
            {
                return;
            }
            self.view.repair(self.session.project());
        }
        if self.p().tracks.iter().any(|t| t.is_audio() && t.armed) {
            if self.p().free_frames() == 0 {
                self.error("No recording space left. Remove unused sources in Project Media.");
                return;
            }
            let result = self.audio.set_input(true);
            if self.check(result).is_none() {
                return;
            }
            if !self.audio.input_ready() {
                self.waiting_input = true;
                self.notify("Waiting for microphone access…");
                return;
            }
        }
        self.begin_take();
    }
    fn begin_take(&mut self) {
        self.waiting_input = false;
        let region = self.p().cycle;
        let start = if self.punch == Punch::Off {
            self.beat().max(0.)
        } else {
            region.start
        };
        let take = Take::new(self.p(), start).and_then(|take| {
            take.prepare(&mut self.audio.client)?;
            Ok(take)
        });
        let Some(mut take) = self.check(take) else {
            if !self.flags.monitor {
                let _ = self.audio.set_input(false);
            }
            return;
        };
        let pre = if self.count_in && !self.playing() {
            -self.bar_shift(start, -1.)
        } else {
            0.
        };
        let result = if self.punch == Punch::Takes {
            take.repeats = Some(region);
            self.audio.client.loop_takes(start - pre, region)
        } else if self.punch != Punch::Off {
            let replace = self.punch == Punch::Replace;
            take.punch = Some((region.end, replace));
            self.audio.client.punch(start - pre, region, replace)
        } else {
            self.audio.client.transport(start - pre, true, Some(start))
        };
        if self.check(result).is_some() {
            if !take.wants_audio() {
                self.view.keyboard = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = self.journal.begin(
                self.session.project(),
                &take,
                self.audio.client.rate,
                self.latency_ms,
            ) {
                self.error(format!("Recording without a backup · {e:#}"));
            }
            self.take = Some(take);
        } else if !self.flags.monitor {
            let _ = self.audio.set_input(false);
        }
    }
    fn finish_take(&mut self) {
        let Some(take) = self.take.take() else {
            return;
        };
        if !self.flags.monitor {
            let _ = self.audio.set_input(false);
        }
        let repeats = take.repeats.is_some();
        let drops = take.drops;
        let xruns = take.xruns;
        let limited = take.limit_reached;
        let rate = self.audio.client.rate;
        let result = take.commit(
            &mut self.session,
            rate,
            self.latency_ms,
            self.quantize_record.then_some(self.view.grid),
        );
        if let Some(ids) = self.check(result) {
            if let Some(&id) = ids.first() {
                self.select(id);
                if repeats {
                    self.view.take_set = None;
                    self.view.pane(Pane::Takes);
                } else {
                    self.view.pane(Pane::Editor);
                }
                if limited {
                    self.error("Partial take kept. The project reached its audio memory limit.");
                } else if drops > 0 || xruns > 0 {
                    self.error(format!(
                        "Take kept · {drops} missing frames · {xruns} buffer underruns. Try a larger buffer."
                    ));
                } else {
                    self.notify(if repeats {
                        "Loop takes recorded · Click a pass or drag to choose a section"
                    } else {
                        "Take recorded"
                    });
                }
            } else {
                self.notify("No notes or audio captured");
            }
        }
    }
    fn monitor(&mut self) {
        if self.locked() {
            return;
        }
        let next = !self.flags.monitor;
        self.audio.resume();
        let result = self.audio.set_input(next);
        if self.check(result).is_some() {
            self.flags.monitor = next;
        }
    }
    fn key(&mut self, key: u8, velocity: u8, record: bool) {
        if key > 127 {
            return;
        }
        let beat = self.audio.client.record_beat();
        if record && let Some(take) = &mut self.take {
            take.midi(beat, key, velocity);
        }
        self.held[key as usize] = velocity > 0;
        if velocity == 0 {
            let _ = self.audio.client.note(0, key, 0);
        } else {
            self.audio.resume();
            let armed =
                self.take.is_some() && self.p().tracks.iter().any(|t| t.armed && t.is_instrument());
            for t in &self.session.project().tracks {
                if t.is_instrument()
                    && (if armed {
                        t.armed
                    } else {
                        t.id == self.view.track
                    })
                {
                    let _ = self.audio.client.note(t.id, key, velocity);
                }
            }
        }
    }
    fn key_down(&self, key: u8) -> bool {
        let keys = self.hardware_keys[key as usize];
        self.held[key as usize]
            || (keys != 0
                && self
                    .p()
                    .tracks
                    .iter()
                    .find(|t| t.id == self.view.track)
                    .is_some_and(|t| keys & (1 << t.midi_channel) != 0))
    }
    fn hardware(&mut self, event: crate::audio::MidiActivity) {
        if event.controller.is_none() {
            let keys = &mut self.hardware_keys[event.key as usize];
            if event.velocity > 0 {
                *keys |= 1 << event.channel;
            } else if event.channel == 0 {
                // Last physical key up also covers routes reassigned while held.
                *keys = 0;
            } else {
                *keys &= !(1 << event.channel);
            }
        }
        if let Some(take) = &mut self.take {
            take.hardware(event);
        }
    }
    fn all_off(&mut self) {
        self.pointer_key = None;
        for k in 0..128 {
            if self.held[k] || self.hardware_keys[k] != 0 {
                self.key(k as u8, 0, true);
            }
        }
        self.hardware_keys.fill(0);
        self.audio.client.all_off();
        self.view.pressed.fill(None);
        self.audition = None;
    }
    fn pointer_note(&mut self, next: Option<u8>, velocity: u8) {
        if self.pointer_key == next {
            return;
        }
        if let Some(old) = self.pointer_key.take() {
            self.key(old, 0, true);
        }
        if let Some(key) = next {
            self.key(key, velocity, true);
        }
        self.pointer_key = next;
    }
    fn preview(&mut self, key: u8, velocity: u8) {
        if self.locked() {
            return;
        }
        if let Some((old, _)) = self.audition.take() {
            self.key(old, 0, false);
        }
        self.key(key, velocity, false);
        self.audition = Some((key, Instant::now()));
    }
    fn refresh_graph(&mut self) {
        if (self.reload || self.installed != self.session.revision()) && self.audio.client.ready() {
            self.view.repair(self.session.project());
            let rate = self.audio.client.rate;
            #[cfg(not(target_arch = "wasm32"))]
            let plan = {
                let alternate = matches!(
                    self.dialog,
                    Some(Dialog::Review {
                        alternate: true,
                        ..
                    })
                );
                let project = self
                    .live
                    .as_ref()
                    .filter(|_| alternate)
                    .and_then(|live| live.agent.review.as_ref()?.draft.as_ref())
                    .map_or_else(|| self.session.project(), |d| &d.project);
                self.rack.compile(project, rate)
            };
            #[cfg(target_arch = "wasm32")]
            let plan = Graph::new(self.session.project(), rate);
            let result = plan.and_then(|g| self.audio.client.update(g, self.replace));
            if self.check(result).is_some() {
                self.installed = self.session.revision();
                self.reload = false;
                self.replace = false;
            }
        }
    }
    fn file_busy(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.live.as_ref().is_some_and(|l| l.operation().is_some())
            || matches!(self.dialog, Some(Dialog::PluginWindow { .. }))
        {
            return true;
        }
        self.files.busy()
    }
    fn advance(&mut self, ctx: &egui::Context) {
        let dt = self.last_tick.elapsed().as_secs_f32();
        self.last_tick = Instant::now();
        self.audio.pump();
        if self.view.bar_grid {
            self.view.grid = self.p().bars().at(self.beat()).meter.bar();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.reload |= self.rack.maintain();
            let recording = self.locked();
            if let Some(live) = &mut self.live
                && !self.files.busy()
                && (live.operation().is_some()
                    || !matches!(
                        self.dialog,
                        Some(Dialog::Confirm(_) | Dialog::PluginWindow { .. })
                    ))
            {
                if ctx.input(|i| i.key_pressed(Key::Escape)) {
                    live.cancel_render();
                }
                let revision = self.session.revision();
                live.poll(crate::agent::Access {
                    session: &mut self.session,
                    audio: Some(&mut self.audio),
                    editor: Some(&mut self.view),
                    recording,
                    editing: matches!(
                        self.dialog,
                        Some(
                            Dialog::Clip(_)
                                | Dialog::Find(_)
                                | Dialog::Crossfade(_)
                                | Dialog::Project(..)
                                | Dialog::Tempo(_)
                                | Dialog::Meter(_)
                                | Dialog::Section(_)
                                | Dialog::Zone(_)
                                | Dialog::Rename(..)
                                | Dialog::MidiTools(_)
                                | Dialog::Stretch { .. }
                                | Dialog::BounceTrack(..)
                                | Dialog::Relink { .. }
                                | Dialog::Review { .. }
                                | Dialog::Plugin
                        )
                    ),
                    library: Some(&self.rack.library),
                });
                if let Some(path) = live.agent.saved.take() {
                    self.files.path = Some(path);
                    self.notify(if self.session.dirty() {
                        "Agent saved a snapshot. Newer edits are still open."
                    } else {
                        "Agent saved the project"
                    });
                } else if self.session.revision() != revision {
                    // Note selections are indices into a replaceable list.
                    self.view.notes.clear();
                    self.notify("Agent updated the project");
                }
            }
            if self.dialog.is_none()
                && !self.locked()
                && self
                    .live
                    .as_ref()
                    .and_then(|l| l.agent.review.as_ref())
                    .is_some_and(|r| r.pending())
            {
                self.dialog = Some(Dialog::Review {
                    alternate: false,
                    accept: false,
                });
            }
        }
        self.view.repair(self.session.project());
        #[cfg(not(target_arch = "wasm32"))]
        let lost = self.audio.retire_failed_output();
        #[cfg(target_arch = "wasm32")]
        let lost = false;
        while let Some(event) = self.audio.next_midi() {
            self.hardware(event);
        }
        if lost || self.audio.client.errors() > 0 {
            self.flags.monitor = false;
            if self.locked() {
                self.stop(false);
            } else {
                self.all_off();
            }
            let _ = self.audio.set_input(false);
            if !lost {
                self.error("Audio or MIDI input failed. Check device access in Settings.");
            }
        }
        if self.waiting_input && self.audio.input_ready() {
            self.begin_take();
        }
        if let Some((k, at)) = self.audition
            && at.elapsed().as_millis() > 240
        {
            self.key(k, 0, false);
            self.audition = None;
        }
        let decay = (-dt * 4.9).exp();
        for (i, d) in self.peaks.iter_mut().enumerate() {
            let peak = self.audio.client.peek(i);
            for k in 0..2 {
                d[k] = peak[k].max(d[k] * decay);
            }
        }
        for (pair, levels) in self.input_peaks.iter_mut().enumerate() {
            let peak = self.audio.client.input_levels(pair);
            for ch in 0..2 {
                levels[ch] = peak[ch].max(levels[ch] * decay);
            }
        }
        let drops = self.audio.client.drops();
        if self.audio.client.synced()
            && !self.audio.client.playing()
            && let Some(take) = &mut self.take
            && take.stop.is_none()
            && (take.punch.is_some() || take.repeats.is_some())
        {
            take.stop(
                take.punch
                    .map_or_else(|| self.audio.client.record_beat(), |(end, _)| end),
            );
            self.stop(false);
        }
        let xruns = self.audio.client.xruns();
        #[cfg(not(target_arch = "wasm32"))]
        let mut backup_issue = self.journal.error();
        if let Some(take) = &mut self.take {
            // Observe stop before draining. An acknowledgement concurrent
            // with this drain belongs to the next tick, never to the next take.
            let finished = take.stop.is_some() && (lost || self.audio.client.synced());
            take.drops = take.drops.saturating_add(drops);
            take.xruns = take.xruns.saturating_add(xruns);
            take.collect_audio(&mut self.audio.client, self.latency_ms);
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = self.journal.collect(
                take,
                self.audio.client.record_beat(),
                self.quantize_record.then_some(self.view.grid),
                finished,
            ) {
                backup_issue = Some(e);
            }
            if finished {
                self.finish_take();
            } else if take.stop.is_none() && take.limit_reached {
                self.stop(false);
            }
        } else if xruns > 0 {
            self.error("Audio buffer underrun. Try a larger buffer in Settings.");
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(e) = backup_issue {
            self.error(format!("Recording backup · {e:#}"));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if lost {
            let beat = self.beat().clamp(0., MAX_BEAT);
            self.audio.fallback(self.session.project(), beat);
            self.rack.clear();
            self.replace = true;
            self.reload = true;
            if !self.notice.as_ref().is_some_and(|n| n.error) {
                self.error("Audio output disconnected. Reconnect in Settings.");
            }
        }
        self.poll_files(ctx);
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.when.elapsed().as_secs_f32() > if n.error { 7. } else { 3. })
        {
            self.notice = None;
        }
    }
}

impl Studio {
    fn draw(&mut self, ctx: &egui::Context) {
        self.hint.clear();
        self.advance(ctx);
        self.keyboard(ctx);
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_quit
            && (self.session.dirty() || self.locked() || self.file_busy())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            #[cfg(not(target_arch = "wasm32"))]
            if matches!(self.dialog, Some(Dialog::Review { .. })) {
                self.dialog = None;
                self.finish_review(false);
            }
            if self.locked() {
                self.stop(false);
                self.error("Take stopped. Save the project before closing.");
            } else if self.file_busy() {
                self.notify("Wait for the file operation to finish before closing");
            } else {
                self.dialog = Some(Dialog::Confirm(dialogs::Next::Quit));
            }
        }
        CentralPanel::default()
            .frame(UiFrame::NONE.fill(BG))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let w = rect.width();
                let h = rect.height();
                self.header_width = if w < 1050. {
                    213.
                } else if w < 1320. {
                    231.
                } else {
                    252.
                };
                self.toolbar_height = if h < 740. { 54. } else { 64. };
                let header = box_at(rect.left(), rect.top(), w, self.toolbar_height);
                let toolbar = box_at(rect.left(), header.bottom(), w, 44.);
                let status = box_at(rect.left(), rect.bottom() - 25., w, 25.);
                let available = (status.top() - toolbar.bottom()).max(0.);
                let lower = if self.view.collapsed {
                    42.
                } else if self.view.bottom_height == 0. {
                    (available * 0.395).clamp(215., 370.)
                } else {
                    self.view
                        .bottom_height
                        .clamp(182., (available - 130.).max(182.))
                };
                let lower = lower.min((available - 82.).max(0.));
                let dock = box_at(rect.left(), status.top() - lower, w, lower);
                let arrangement = Rect::from_min_max(toolbar.left_bottom(), dock.right_top());
                self.header(ui, header);
                self.tools(ui, toolbar);
                if arrangement.height() > 50. {
                    self.arrange(ui, arrangement);
                }
                if lower > 0. {
                    let resize = ui
                        .interact(
                            box_at(dock.left(), dock.top() - 3., w, 6.),
                            ui.id().with("dock height"),
                            Sense::drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeVertical);
                    if resize.dragged()
                        && let Some(y) = resize.interact_pointer_pos().map(|pos| pos.y)
                    {
                        self.view.collapsed = false;
                        self.view.bottom_height = status.top() - y;
                    }
                    self.dock(ui, dock);
                    if resize.hovered() || resize.dragged() {
                        hline(ui.painter(), dock.left(), dock.right(), dock.top(), MINT);
                    }
                }
                self.status(ui, status);
            });
        self.dialogs(ctx);
        #[cfg(all(feature = "screenshot", not(target_arch = "wasm32")))]
        screenshot::capture(ctx);
        if ctx.input(|i| i.pointer.any_released() || !i.focused) {
            self.pointer_note(None, 0);
            self.touch = None;
            self.session.finish();
        }
        self.audio.client.target(self.view.track);
        let flags = self.flags;
        #[cfg(not(target_arch = "wasm32"))]
        let flags = if matches!(self.dialog, Some(Dialog::Review { .. })) {
            Flags {
                monitor: false,
                ..flags
            }
        } else {
            flags
        };
        let _ = self.audio.client.flags(flags);
        let _ = self.audio.client.monitor(self.monitor);
        self.refresh_graph();
        #[cfg(target_arch = "wasm32")]
        self.audio.flush();
        let busy = self.playing()
            || self.locked()
            || self.flags.monitor
            || self.audition.is_some()
            || self.audio.client.audition().is_some()
            || self.held.iter().any(|key| *key)
            || self.peaks[MAX_TRACKS][0] > 0.0001
            || !self.audio.settings.midi.is_empty();
        ctx.request_repaint_after(Duration::from_millis(if busy { 16 } else { 120 }));
    }
}

impl eframe::App for Studio {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.draw(ctx);
    }
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.07, 0.08, 0.10, 1.]
    }
}
