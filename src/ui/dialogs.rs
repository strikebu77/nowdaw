mod levels;
mod meter;
mod notes;
#[cfg(not(target_arch = "wasm32"))]
mod review;
mod section;
mod tempo;
mod zone;
use super::*;
use crate::audio::Devices;
use files::ExportMode;
use nowdaw_engine::{Meter, WavFormat};

#[derive(Clone, Copy)]
pub(super) enum Next {
    New(bool),
    Quit,
    Open,
    Recover,
    #[cfg(not(target_arch = "wasm32"))]
    RecoverTake,
    Dropped,
}
#[derive(Clone, Copy)]
pub(super) enum Name {
    Track(Id),
    Clip(Id),
    Project,
    Marker(f64),
}
pub(super) enum Dialog {
    Confirm(Next),
    Help,
    Find(find::Find),
    Media(media::Media),
    Export,
    Crossfade(crossfade::Join),
    Levels(Box<levels::Levels>),
    BounceTrack(Id, f64),
    Stretch {
        clip: Id,
        length: f64,
        pitch: f64,
    },
    Rename(Name, String, bool),
    Position(f64),
    Project(f64, Meter, Region, Option<MusicalKey>),
    MidiTools(notes::Tools),
    Tempo(tempo::Draft),
    Meter(meter::Draft),
    Section(section::Draft),
    Zone(zone::Draft),
    Clip(Box<Clip>),
    Settings(Preferences, Devices),
    #[cfg(not(target_arch = "wasm32"))]
    Plugin,
    #[cfg(not(target_arch = "wasm32"))]
    Review {
        alternate: bool,
        accept: bool,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Relink {
        track: Id,
        id: Id,
        all: bool,
    },
    #[cfg(not(target_arch = "wasm32"))]
    PluginWindow {
        track: Id,
        id: Id,
        keep: bool,
    },
}
fn primary(ui: &mut Ui, label: &str) -> bool {
    ui.add(
        Button::new(RichText::new(label).color(INK).font(bold(13.)))
            .fill(MINT)
            .corner_radius(6),
    )
    .clicked()
}
fn action(ui: &mut Ui, label: &str, done: &mut bool) -> bool {
    ui.add_space(7.);
    let mut go = false;
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 30.),
        Layout::right_to_left(Align::Center),
        |ui| {
            go = primary(ui, label);
            *done |= ui.button("Cancel").clicked();
        },
    );
    go
}
fn heading(ui: &mut Ui, s: &str) {
    ui.heading(s);
    ui.add_space(5.);
}
fn muted(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).color(SUB).size(12.));
}
fn device(ui: &mut Ui, id: &str, name: &mut String, choices: &[String], empty: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([108., 24.], Label::new(id));
        ComboBox::from_id_salt(id)
            .width(249.)
            .selected_text(if name.is_empty() {
                empty
            } else {
                name.as_str()
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(name, String::new(), empty);
                for item in choices {
                    ui.selectable_value(name, item.clone(), item);
                }
            });
    });
}

impl Studio {
    pub(super) fn project_settings(&mut self) {
        let p = self.p();
        self.dialog = Some(Dialog::Project(p.bpm, p.meter, p.cycle, p.key));
    }
    pub(super) fn show_stretch(&mut self, id: Id) {
        if let Ok(c) = self.p().clip(id)
            && !c.is_midi()
        {
            if c.length < MIN_BEAT {
                self.notify("Choose a longer region for time stretching");
                return;
            }
            self.dialog = Some(Dialog::Stretch {
                clip: id,
                length: c.length,
                pitch: 0.,
            });
        }
    }
    pub(super) fn clip_settings(&mut self, id: Id) {
        if let Ok(clip) = self.p().clip(id) {
            self.dialog = Some(Dialog::Clip(Box::new(clip.clone())));
        }
    }
    pub(super) fn marker(&mut self, beat: f64) {
        let near = self
            .p()
            .markers
            .iter()
            .filter(|m| (m.beat - beat).abs() <= self.view.grid)
            .min_by(|a, b| (a.beat - beat).abs().total_cmp(&(b.beat - beat).abs()));
        self.rename(Name::Marker(near.map_or(beat, |m| m.beat)));
    }
    pub(super) fn rename(&mut self, which: Name) {
        let p = self.p();
        let value = match which {
            Name::Project => p.name.clone(),
            Name::Track(id) => p.track(id).map(|t| t.name.clone()).unwrap_or_default(),
            Name::Clip(id) => p.clip(id).map(|c| c.name.clone()).unwrap_or_default(),
            Name::Marker(beat) => p
                .markers
                .iter()
                .find(|m| m.beat == beat)
                .map(|m| m.name.clone())
                .unwrap_or_default(),
        };
        self.dialog = Some(Dialog::Rename(which, value, true));
    }
    pub(super) fn settings(&mut self) {
        if self.locked() {
            self.notify("Stop recording before changing devices");
            return;
        }
        self.dialog = Some(Dialog::Settings(self.preferences(), Audio::devices()));
    }
    fn configure(&mut self, settings: Settings) -> bool {
        let beat = self.beat().max(0.);
        self.all_off();
        #[cfg(target_arch = "wasm32")]
        {
            self.audio = Audio::silent(self.p(), "Reconnecting".into());
        }
        match Audio::open(self.p(), settings) {
            Ok(new) => {
                self.audio = new;
                self.flags.monitor = false;
                self.reload = true;
                self.replace = true;
                #[cfg(not(target_arch = "wasm32"))]
                self.rack.clear();
                self.audio.resume();
                self.seek(beat);
                self.notify("Audio and MIDI settings applied");
                true
            }
            Err(e) => {
                self.error(format!("Could not open device · {e:#}"));
                false
            }
        }
    }
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        // Do not inherit a previous, taller dialog's interaction area.
        let id = egui::Id::new((
            "studio dialog",
            std::mem::discriminant(&dialog),
            matches!(dialog, Dialog::Export) && self.files.mode == ExportMode::Midi,
        ));
        let modal = Modal::new(id)
            .frame(UiFrame::window(&ctx.style()).fill(BAR).inner_margin(22))
            .show(ctx, |ui| self.dialog_body(ui, &mut dialog));
        if !modal.inner && !modal.should_close() {
            self.dialog = Some(dialog);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Dialog::Review { accept, .. } = dialog {
            self.finish_review(accept);
        }
        if matches!(dialog, Dialog::Media(_) | Dialog::Zone(_)) {
            let _ = self.audio.client.preview_asset(None);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Dialog::PluginWindow { id, keep, .. } = dialog {
            self.rack.close_editor(id, keep);
            self.reload = true;
        }
    }

    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        let mut done = false;
        ui.set_width(398.);
        ui.spacing_mut().item_spacing = vec2(8., 9.);
        match dialog {
            #[cfg(not(target_arch = "wasm32"))]
            Dialog::Review { alternate, accept } => {
                return self.review_dialog(ui, alternate, accept);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Dialog::PluginWindow { track, id, keep } => {
                heading(ui, "Plugin editor");
                muted(
                    ui,
                    "Edit the plugin in its floating window. Apply or close the plugin window to keep the changes as one undo step. Cancel restores the previous settings.",
                );
                let apply = action(ui, "Apply & close", &mut done);
                if !done && (apply || self.rack.editor_closed(*id)) {
                    let model = self
                        .p()
                        .fx(*track)
                        .ok()
                        .and_then(|v| v.iter().find(|fx| fx.id == *id))
                        .and_then(|f| f.external.clone());
                    if let Some(model) = model {
                        let result = self.rack.snapshot(*id, &model);
                        if let Some(next) = self.check(result) {
                            *keep = self
                                .edit("Plugin editor", |p| {
                                    let f = p
                                        .fx_mut(*track)?
                                        .iter_mut()
                                        .find(|f| f.id == *id)
                                        .context("plugin removed")?;
                                    f.external = Some(Box::new(next));
                                    Ok(())
                                })
                                .is_some();
                        }
                    }
                    done = true;
                }
            }
            Dialog::Media(state) => done = self.media_dialog(ui, state),
            Dialog::Stretch {
                clip,
                length,
                pitch,
            } => {
                let Ok(c) = self.p().clip(*clip) else {
                    return true;
                };
                let original = c.length;
                let timeline = self.p().timeline();
                let seconds = timeline.duration(c.beat, c.end());
                let range = (timeline.after(c.beat, seconds * 0.25) - c.beat).max(MIN_BEAT)
                    ..=(timeline.after(c.beat, seconds * 4.) - c.beat).min(MAX_BEAT - c.beat);
                heading(ui, "Time & pitch");
                ui.horizontal(|ui| {
                    ui.add(Label::new(RichText::new(&c.name).strong().color(MINT)).truncate());
                });
                ui.spacing_mut().slider_width = 184.;
                ui.add(
                    Slider::new(length, range.clone())
                        .logarithmic(true)
                        .text("Length (beats)")
                        .max_decimals(4),
                );
                ui.horizontal(|ui| {
                    for (label, beats) in [
                        ("Half", original * 0.5),
                        ("Original", original),
                        ("Double", original * 2.),
                        ("Fit loop length", self.p().cycle.len()),
                    ] {
                        if ui
                            .add_enabled(range.contains(&beats), Button::new(label))
                            .clicked()
                        {
                            *length = beats;
                        }
                    }
                });
                let duration = timeline.duration(c.beat, c.beat + *length);
                let ratio = duration / seconds;
                muted(
                    ui,
                    &format!(
                        "{:.2} bars   ·   {:.3} s   ·   {:.1}% of original length",
                        self.p().bars().number(c.beat + *length) - self.p().bars().number(c.beat),
                        duration,
                        ratio * 100.
                    ),
                );
                ui.separator();
                ui.add(
                    Slider::new(pitch, -12.0..=12.)
                        .step_by(0.01)
                        .text("Pitch (semitones)")
                        .max_decimals(2),
                );
                ui.horizontal(|ui| {
                    for (label, value) in [
                        ("−12", -12.),
                        ("−7", -7.),
                        ("−1", -1.),
                        ("Reset", 0.),
                        ("+1", 1.),
                        ("+7", 7.),
                        ("+12", 12.),
                    ] {
                        if ui.button(label).clicked() {
                            *pitch = value;
                        }
                    }
                });
                let valid = (0.25..=4.).contains(&(ratio * 2f64.powf(*pitch / 12.)));
                if valid {
                    muted(
                        ui,
                        "Creates a new source for this clip. The original stays in Project Media. You can undo both changes together.",
                    );
                } else {
                    ui.colored_label(Color32::from_rgb(255,176,112), "Reduce the pitch shift or length change to keep the combined stretch between 25% and 400%.");
                }
                ui.add_space(7.);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 30.),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        let changed = *length != original || *pitch != 0.;
                        if ui
                            .add_enabled_ui(valid && changed, |ui| primary(ui, "Apply"))
                            .inner
                        {
                            self.stretch_clip(*clip, *length, *pitch);
                            done = true;
                        }
                        done |= ui.button("Cancel").clicked();
                    },
                );
            }
            Dialog::BounceTrack(id, tail) => {
                heading(ui, "Bounce in place");
                if let Ok(t) = self.p().track(*id) {
                    ui.label(RichText::new(&t.name).strong().color(MINT));
                    muted(
                        ui,
                        "Render the track and its inserts to a new audio track. The original is muted and stays editable. Mixer settings, sends and automation remain adjustable.",
                    );
                    ui.add(
                        Slider::new(tail, 0.0..=30.)
                            .text("Effect tail (seconds)")
                            .max_decimals(2),
                    );
                    muted(
                        ui,
                        &format!(
                            "Stereo   ·   {} kHz   ·   32-bit float",
                            self.audio.client.rate as f64 / 1000.
                        ),
                    );
                    if action(ui, "Bounce track", &mut done) {
                        self.bounce_in_place(*id, *tail);
                        done = true;
                    }
                } else {
                    done = true;
                }
            }
            Dialog::Confirm(next) => {
                heading(ui, "Unsaved changes");
                ui.label(format!(
                    "Save changes to “{}” before continuing?",
                    self.p().name
                ));
                ui.add_space(9.);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 30.),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if primary(
                            ui,
                            if cfg!(target_arch = "wasm32") {
                                "Download & continue"
                            } else {
                                "Save & continue"
                            },
                        ) {
                            self.save_then(false, Some(*next));
                            done = true;
                        }
                        done |= ui.button("Cancel").clicked();
                        if ui
                            .button(RichText::new("Discard changes").color(RED))
                            .clicked()
                        {
                            self.proceed(*next);
                            done = true;
                        }
                    },
                );
            }
            Dialog::Rename(which, value, first) => {
                let marker = matches!(*which, Name::Marker(_));
                heading(
                    ui,
                    if marker {
                        "Arrangement marker"
                    } else {
                        "Rename"
                    },
                );
                let edit = ui.add(
                    TextEdit::singleline(value)
                        .hint_text("Name")
                        .char_limit(180)
                        .desired_width(f32::INFINITY),
                );
                if *first {
                    edit.request_focus();
                    *first = false;
                }
                if let Name::Marker(beat) = *which
                    && self.p().markers.iter().any(|m| m.beat == beat)
                    && ui.button("Delete marker").clicked()
                {
                    self.command("Delete marker", Edit::Marker { beat, name: None });
                    done = true;
                }
                if (action(ui, "Apply", &mut done) || ctx.input(|i| i.key_pressed(Key::Enter)))
                    && !value.trim().is_empty()
                {
                    let name = value.trim().to_owned();
                    let target = *which;
                    self.edit("Rename", |p| {
                        match target {
                            Name::Project => p.name = name,
                            Name::Track(id) => p.track_mut(id)?.name = name,
                            Name::Clip(id) => p.clip_mut(id)?.name = name,
                            Name::Marker(beat) => {
                                Edit::Marker {
                                    beat,
                                    name: Some(name),
                                }
                                .apply(p)?;
                            }
                        }
                        Ok(())
                    });
                    done = true;
                }
            }
            Dialog::Position(bar) => {
                heading(ui, "Go to bar");
                ui.add(
                    DragValue::new(bar)
                        .range(1.0..=self.p().bars().number(MAX_BEAT))
                        .speed(0.1)
                        .prefix("Bar  "),
                );
                if action(ui, "Go", &mut done) {
                    self.seek(self.p().bars().beat(*bar));
                    done = true;
                }
            }
            Dialog::MidiTools(tools) => done = self.note_dialog(ui, tools),
            Dialog::Tempo(draft) => done = self.tempo_dialog(ui, draft),
            Dialog::Meter(draft) => done = self.meter_dialog(ui, draft),
            Dialog::Section(draft) => done = self.section_dialog(ui, draft),
            Dialog::Zone(draft) => done = self.zone_dialog(ui, draft),
            Dialog::Project(bpm, meter, cycle, key) => {
                heading(ui, "Project settings");
                ui.add(Slider::new(bpm, 20.0..=400.).text("BPM").max_decimals(2));
                ui.horizontal(|ui| {
                    ui.label("Initial time signature");
                    ui.add(DragValue::new(&mut meter.beats).range(1..=32));
                    ui.label("/");
                    ComboBox::from_id_salt("meter")
                        .selected_text(meter.unit.to_string())
                        .show_ui(ui, |ui| {
                            for n in [1, 2, 4, 8, 16, 32] {
                                ui.selectable_value(&mut meter.unit, n, n.to_string());
                            }
                        });
                });
                ui.separator();
                notes::key_controls(ui, key);
                ui.separator();
                ui.label("Loop range in quarter-note beats");
                ui.horizontal(|ui| {
                    ui.add(
                        DragValue::new(&mut cycle.start)
                            .range(0.0..=MAX_BEAT)
                            .speed(0.25)
                            .prefix("Start  "),
                    );
                    ui.add(
                        DragValue::new(&mut cycle.end)
                            .range(0.0..=MAX_BEAT)
                            .speed(0.25)
                            .prefix("End  "),
                    );
                });
                muted(
                    ui,
                    "Audio stays at its recorded speed when you change tempo.",
                );
                if cycle.validate().is_err() {
                    ui.colored_label(RED, "End must be after start.");
                }
                if action(ui, "Apply", &mut done) && cycle.validate().is_ok() {
                    self.edit("Project settings", |p| {
                        p.set_bpm(*bpm)?;
                        p.meter = *meter;
                        p.cycle = *cycle;
                        p.key = *key;
                        Ok(())
                    });
                    done = true;
                }
            }
            Dialog::Crossfade(panel) => done = panel.show(ui, self),
            Dialog::Clip(c) => {
                heading(ui, "Clip settings");
                ui.add(
                    TextEdit::singleline(&mut c.name)
                        .desired_width(f32::INFINITY)
                        .char_limit(180),
                );
                ui.horizontal(|ui| {
                    let minimum = c.minimum_length();
                    ui.add(
                        DragValue::new(&mut c.beat)
                            .speed(0.25)
                            .range(0.0..=MAX_BEAT)
                            .prefix("Start  ")
                            .suffix(" beats"),
                    );
                    ui.add(
                        DragValue::new(&mut c.length)
                            .speed(0.25)
                            .range(minimum..=MAX_BEAT)
                            .max_decimals(8)
                            .prefix("Length  ")
                            .suffix(" beats"),
                    );
                });
                ui.add(
                    Slider::new(&mut c.gain_db, -90.0..=24.)
                        .text("Gain (dB)")
                        .max_decimals(1),
                );
                ui.add(Slider::new(&mut c.transpose, -48..=48).text("Transpose (st)"));
                for (i, label) in ["Fade in (beats)", "Fade out (beats)"]
                    .into_iter()
                    .enumerate()
                {
                    let mut length = c.fade_line(i).0;
                    if ui
                        .add(Slider::new(&mut length, 0.0..=c.length).text(label))
                        .changed()
                    {
                        c.set_fade(i, length);
                    }
                }
                ui.checkbox(&mut c.muted, "Mute clip");
                if let Content::Audio {
                    speed, channels, ..
                } = &mut c.content
                {
                    ui.horizontal(|ui| {
                        ui.label("Source channels");
                        ui.selectable_value(channels, Channels::Stereo, "Stereo");
                        ui.selectable_value(channels, Channels::Left, "Left");
                        ui.selectable_value(channels, Channels::Right, "Right");
                    });
                    ui.add(
                        Slider::new(speed, 0.125..=8.)
                            .logarithmic(true)
                            .text("Speed ×")
                            .max_decimals(3),
                    );
                    muted(
                        ui,
                        "Speed and transposition change playback rate. Adjust the clip length to expose more of the source.",
                    );
                } else {
                    ui.separator();
                    ui.label("Quantization");
                    ui.add(
                        Slider::new(&mut self.view.editor.strength, 0.0..=1.)
                            .text("Strength")
                            .max_decimals(2),
                    );
                    ui.add(
                        Slider::new(&mut self.view.editor.swing, 0.0..=0.75)
                            .text("Swing")
                            .max_decimals(2),
                    );
                    muted(ui, "Press Q to apply these settings to the selected notes.");
                }
                if action(ui, "Apply", &mut done) && !c.name.trim().is_empty() {
                    self.edit("Clip settings", |p| {
                        *p.clip_mut(c.id)? = (**c).clone();
                        Ok(())
                    });
                    done = true;
                }
            }
            Dialog::Settings(prefs, devices) => {
                let settings = &mut prefs.devices;
                heading(ui, "Audio & MIDI");
                #[cfg(not(target_arch = "wasm32"))]
                {
                    device(
                        ui,
                        "Output",
                        &mut settings.output,
                        &devices.outputs,
                        "System output",
                    );
                    device(
                        ui,
                        "Input",
                        &mut settings.input,
                        &devices.inputs,
                        "System input",
                    );
                }
                #[cfg(target_arch = "wasm32")]
                muted(
                    ui,
                    "Web Audio uses your browser’s input and output devices. Web MIDI access is requested for this session only.",
                );
                ui.horizontal(|ui| {
                    ui.label("Input channel");
                    let mut channel = settings.channel + 1;
                    ui.add(
                        DragValue::new(&mut channel)
                            .range(1..=if cfg!(target_arch = "wasm32") { 2 } else { 64 }),
                    );
                    settings.channel = channel - 1;
                    ui.checkbox(
                        &mut settings.stereo,
                        if cfg!(target_arch = "wasm32") {
                            "Stereo pair"
                        } else {
                            "Stereo / multichannel"
                        },
                    );
                });
                #[cfg(not(target_arch = "wasm32"))]
                ui.horizontal(|ui| {
                    ui.label("Buffer size");
                    ComboBox::from_id_salt("buffer")
                        .selected_text(if settings.buffer == 0 {
                            "Device default".into()
                        } else {
                            format!("{} frames", settings.buffer)
                        })
                        .show_ui(ui, |ui| {
                            for n in [0, 64, 128, 256, 512, 1024, 2048] {
                                ui.selectable_value(
                                    &mut settings.buffer,
                                    n,
                                    if n == 0 {
                                        "Device default".into()
                                    } else {
                                        format!("{n} frames")
                                    },
                                );
                            }
                        });
                });
                device(ui, "MIDI input", &mut settings.midi, &devices.midi, "Off");
                ui.separator();
                ui.checkbox(&mut prefs.count_in, "One-bar count-in");
                ui.checkbox(&mut prefs.quantize, "Quantize new MIDI takes to the grid");
                #[cfg(not(target_arch="wasm32"))]
                ui.checkbox(&mut prefs.recording_backup,"Back up the last take while recording")
                    .on_hover_text("Keep one local recording backup. Disabling this leaves the previous copy in place.");
                ui.add(Slider::new(&mut prefs.latency_ms, 0..=400).text("Recording offset (ms)"));
                muted(
                    ui,
                    "Input monitoring sends armed tracks to your speakers. Use headphones to avoid feedback.",
                );
                if ui
                    .button(if self.flags.monitor {
                        "Disable monitoring"
                    } else {
                        "Enable input monitoring"
                    })
                    .clicked()
                    && (self.flags.monitor
                        || (settings == &self.audio.settings && self.audio.issue.is_none())
                        || self.configure(settings.clone()))
                {
                    self.monitor();
                }
                #[cfg(target_arch = "wasm32")]
                {
                    ui.separator();
                    ui.checkbox(
                        &mut prefs.web_autosave,
                        "Keep a recovery copy in this browser",
                    );
                    muted(
                        ui,
                        "Autosaves edits and audio locally every 30 seconds. Turning this off keeps the last copy until you clear site data.",
                    );
                }
                if action(ui, "Apply settings", &mut done)
                    && ((settings == &self.audio.settings && self.audio.issue.is_none())
                        || self.configure(settings.clone()))
                {
                    self.count_in = prefs.count_in;
                    self.quantize_record = prefs.quantize;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        self.journal.enabled = prefs.recording_backup;
                    }
                    self.latency_ms = prefs.latency_ms;
                    #[cfg(target_arch = "wasm32")]
                    self.set_web_autosave(prefs.web_autosave);
                    self.save_preferences();
                    done = true;
                }
            }
            Dialog::Find(find) => done = self.find_dialog(ui, find),
            Dialog::Help => {
                heading(ui, "Keyboard shortcuts");
                ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 170.).max(200.))
                    .show(ui, |ui| {
                        egui::Grid::new("shortcuts")
                            .num_columns(2)
                            .spacing([22., 8.])
                            .show(ui, |ui| {
                                for (key, description) in [
                                    ("Cmd/Ctrl + /", "Find commands, tracks and clips"),
                                    ("Space / Enter", "Play, pause / return to start"),
                                    ("R   P   L   C", "Record, punch, loop, metronome"),
                                    ("Shift+P", "Record multiple loop takes"),
                                    ("Shift + M / D / U", "Monitor mono, dim, mute"),
                                    ("1   2   3   4", "Select, draw, split, erase"),
                                    ("A   G   Q   T", "Automation, snap, quantize, MIDI tools"),
                                    ("E   M   V   Tab", "Editor, mixer, devices, collapse"),
                                    ("K   Z / X", "Computer keyboard, octave down / up"),
                                    (
                                        "A W S E D F T G Y H U J K",
                                        "Play C through C in keyboard mode",
                                    ),
                                    (
                                        "Cmd/Ctrl + O / S / I / B",
                                        "Open, save, import, project media",
                                    ),
                                    ("Cmd/Ctrl + Z / Shift Z", "Undo / redo"),
                                    (
                                        "Cmd/Ctrl + D / E / J / L",
                                        "Duplicate, split, consolidate, loop",
                                    ),
                                    ("Cmd/Ctrl + C / X / V", "Copy, cut, paste"),
                                    ("Cmd/Ctrl + G / Shift M", "Group tracks, tempo map"),
                                    ("Cmd/Ctrl + F", "Crossfade adjoining audio clips"),
                                    ("Cmd/Ctrl + Shift D", "Repeat, insert or delete time"),
                                    ("Arrows + Shift", "Nudge, transpose, larger steps"),
                                    ("Alt + drag / scroll", "Copy clip / zoom timeline"),
                                    ("Shift + click", "Extend selection"),
                                    ("Escape", "Cancel drag, stop a take or exit keyboard mode"),
                                ] {
                                    ui.label(RichText::new(key).color(MINT).size(12.));
                                    ui.label(description);
                                    ui.end_row();
                                }
                            });
                    });
                if ui.button("Close").clicked() {
                    done = true;
                }
            }
            Dialog::Levels(panel) => done = self.levels_dialog(ui, panel),
            Dialog::Export => {
                heading(ui, "Export");
                let mut modes = vec![ExportMode::Mix, ExportMode::Loop, ExportMode::Track];
                #[cfg(not(target_arch = "wasm32"))]
                {
                    modes.push(ExportMode::Stems);
                    if self.p().tracks.iter().any(Track::is_bus) {
                        modes.push(ExportMode::Groups);
                    } else if self.files.mode == ExportMode::Groups {
                        self.files.mode = ExportMode::Stems;
                    }
                }
                modes.push(ExportMode::Midi);
                ui.horizontal_wrapped(|ui| {
                    for mode in modes {
                        ui.selectable_value(&mut self.files.mode, mode, mode.label());
                    }
                });
                let mode = self.files.mode;
                ui.separator();
                if mode != ExportMode::Midi {
                    ui.label("Stereo WAV");
                    ui.horizontal(|ui| {
                        for rate in [44100, 48000, 88200, 96000] {
                            ui.selectable_value(
                                &mut self.export.rate,
                                rate,
                                format!("{} kHz", rate as f32 / 1000.),
                            );
                        }
                    });
                    ui.horizontal(|ui| {
                        for (format, s) in [
                            (WavFormat::Pcm16, "16-bit"),
                            (WavFormat::Pcm24, "24-bit"),
                            (WavFormat::Float32, "32-bit float"),
                        ] {
                            ui.selectable_value(&mut self.export.format, format, s);
                        }
                    });
                    ui.add(
                        Slider::new(&mut self.export.tail, 0.0..=15.)
                            .text("Effect tail (s)")
                            .max_decimals(2),
                    );
                    let length = if mode == ExportMode::Loop {
                        self.p().cycle.len()
                    } else {
                        self.p().end()
                    };
                    let first = if mode == ExportMode::Loop {
                        self.p().cycle.start
                    } else {
                        0.
                    };
                    let time =
                        self.p().timeline().duration(first, first + length) + self.export.tail;
                    muted(
                        ui,
                        &format!(
                            "Duration  {:02}:{:05.2}   ·   {:.1} MB per file",
                            time as u32 / 60,
                            time % 60.,
                            time * self.export.rate as f64 * self.export.format.bits() as f64
                                / 4_000_000.
                        ),
                    );
                    if mode == ExportMode::Stems {
                        muted(
                            ui,
                            "Each track gets a separate file before master processing. All stems start together.",
                        );
                    }
                    if mode == ExportMode::Groups {
                        muted(
                            ui,
                            "One file per top-level bus and ungrouped track, before master processing. Member tracks stay together.",
                        );
                    }
                    if mode == ExportMode::Track {
                        muted(
                            ui,
                            &format!(
                                "Selected track   ·   {}",
                                self.p().track(self.view.track).map_or("None", |t| &t.name)
                            ),
                        );
                    }
                } else {
                    muted(
                        ui,
                        "Export MIDI notes, velocity, tempo, time signature and markers to a Standard MIDI file.",
                    );
                }
                ui.add_space(7.);
                ui.horizontal(|ui| {
                    if mode.can_analyze() && ui.button("Analyze levels").clicked() {
                        let result = self.analyze_mix();
                        self.check(result);
                        done = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary(ui, "Export…") {
                            let result = self.do_export(0.);
                            self.check(result);
                            done = true;
                        }
                        done |= ui.button("Cancel").clicked();
                    });
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            Dialog::Plugin | Dialog::Relink { .. } => {
                let target = if let Dialog::Relink { track, id, all } = dialog {
                    let Some(ext) = self
                        .p()
                        .effect(*track, *id)
                        .ok()
                        .and_then(|fx| fx.external.as_deref())
                    else {
                        return true;
                    };
                    heading(ui, "Relink plugin");
                    ui.strong(&ext.name);
                    ui.add(Label::new(RichText::new(&ext.path).color(SUB)).truncate())
                        .on_hover_text(&ext.path);
                    muted(
                        ui,
                        "Select the same plugin at its new location. NowDAW checks the saved state and controls before updating the path.",
                    );
                    ui.checkbox(all, "Update matching inserts across the project");
                    Some((*track, *id, *all))
                } else {
                    heading(ui, "Load a trusted CLAP or VST3 plugin");
                    muted(
                        ui,
                        "Choose a mono or stereo effect or an instrument with a note input. Instruments take the first slot on a MIDI track.",
                    );
                    None
                };
                ui.label("The selected plugin runs native code in NowDAW. Only choose a plugin from a source you trust.");
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                if ui.button("Select a .vst3 bundle folder…").clicked() {
                    self.load_plugin(true, target);
                    done = true;
                }
                if action(ui, "Choose plugin…", &mut done) {
                    self.load_plugin(false, target);
                    done = true;
                }
            }
        }
        done
    }
}
