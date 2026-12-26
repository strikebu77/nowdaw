use super::*;
use nowdaw_engine::{Effect, FxKind, Instrument};

impl Studio {
    pub(super) fn add_insert(&mut self, track: Id, kind: FxKind) {
        if self
            .command(
                "Add insert",
                Edit::AddEffect {
                    track,
                    kind,
                    params: None,
                },
            )
            .is_some()
        {
            self.view.fx_index = self.p().fx(track).unwrap_or_default().len();
        }
    }
    pub(super) fn devices(&mut self, ui: &mut Ui, r: Rect) {
        let track = if self.view.master { 0 } else { self.view.track };
        let t = self.p().track(track).ok();
        let name = t.map_or("Master", |t| &t.name).to_string();
        let color = t.map_or(MINT, |t| CATALOG[t.color]);
        let instrument = t.map(|t| t.instrument.clone());
        let side = box_at(r.left(), r.top(), self.header_width, r.height());
        let p = ui.painter().clone();
        fill(&p, side, 0, BAR);
        label_fit(
            &p,
            box_at(side.left() + 16., side.top() + 5., side.width() - 32., 28.),
            &name,
            13.5,
            color,
            true,
        );
        let add = button(
            ui,
            box_at(
                side.left() + 11.,
                side.bottom() - 39.,
                side.width() - 22.,
                29.,
            ),
            ic::PLUS,
            "Add device",
            false,
            "Add an effect or plugin",
        );
        popup(&add, 215., |ui| {
            for kind in FxKind::BUILTINS {
                if menu(ui, ic::WAVE_SINE, kind.label(), "") {
                    self.add_insert(track, kind);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                ui.separator();
                if menu(ui, ic::PLUG, "Load CLAP or VST3…", "") {
                    self.dialog = Some(Dialog::Plugin);
                }
                let list = self.rack.library.descriptors().to_vec();
                for d in list {
                    if menu(ui, ic::PLUG, &d.name, d.kind().label()) {
                        self.insert_plugin(track, &d);
                    }
                }
            }
        });
        let chain = self.p().fx(track).unwrap_or_default().to_vec();
        self.view.fx_index = self.view.fx_index.min(chain.len());
        let list = box_at(
            side.left() + 9.,
            side.top() + 37.,
            side.width() - 18.,
            side.height() - 81.,
        );
        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            ui.set_clip_rect(list);
            ScrollArea::vertical()
                .id_salt("inserts")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    for i in 0..=chain.len() {
                        let (rr, response) =
                            ui.allocate_exact_size(vec2(list.width() - 7., 29.), Sense::click());
                        if response.clicked() {
                            self.view.fx_index = i;
                        }
                        let active = self.view.fx_index == i;
                        let p = ui.painter();
                        fill(
                            p,
                            rr,
                            5,
                            if active {
                                mix(PANEL, color, 0.12)
                            } else if response.hovered() {
                                HOVER
                            } else {
                                PANEL
                            },
                        );
                        let (glyph, title) = if i == 0
                            && chain
                                .first()
                                .is_some_and(|fx| fx.is_instrument() && fx.enabled)
                        {
                            (ic::PIANO_KEYS, "Play instrument")
                        } else if i == 0 {
                            instrument
                                .as_ref()
                                .map_or((ic::SPEAKER_HIGH, "Master output"), |ins| {
                                    (voice_icon(ins.voice), ins.voice.label())
                                })
                        } else {
                            (ic::POWER, chain[i - 1].name())
                        };
                        let fg = if i != 0 && !chain[i - 1].enabled {
                            DIM
                        } else if active {
                            color
                        } else {
                            SOFT
                        };
                        icon(p, pos2(rr.left() + 16., rr.center().y), glyph, 16., fg);
                        label_fit(
                            p,
                            box_at(rr.left() + 34., rr.top(), rr.width() - 56., rr.height()),
                            title,
                            12.,
                            fg,
                            active,
                        );
                        if i > 0 {
                            let power = hit(
                                ui,
                                box_at(rr.left(), rr.top(), 30., rr.height()),
                                ("power", i),
                                "Bypass insert",
                            );
                            if power.clicked() {
                                self.power(track, &chain[i - 1]);
                            }
                            mono(
                                p,
                                pos2(rr.right() - 9., rr.center().y),
                                Align2::RIGHT_CENTER,
                                i,
                                10.,
                                SUB,
                            );
                        }
                    }
                });
        });
        let body = Rect::from_min_max(side.right_top(), r.right_bottom());
        fill(&p, body, 0, rgb(0x171a20));
        let fx = self.view.fx_index;
        if fx == 0 {
            if let Some(plugin) = chain.first().filter(|fx| fx.is_instrument() && fx.enabled) {
                let area = body.shrink2(vec2(19., 12.));
                label_fit(
                    &p,
                    box_at(area.left(), area.top(), area.width() - 320., 29.),
                    plugin.name(),
                    14.,
                    color,
                    true,
                );
                self.midi_input(
                    ui,
                    track,
                    box_at(area.right() - 308., area.top(), 128., 29.),
                );
                if button(
                    ui,
                    box_at(area.right() - 169., area.top(), 169., 29.),
                    ic::FADERS,
                    "Plugin controls",
                    false,
                    "Edit the plugin instrument",
                )
                .clicked()
                {
                    self.view.fx_index = 1;
                }
                let keys = box_at(
                    area.left(),
                    area.top() + 41.,
                    area.width().min(790.),
                    area.height() - 48.,
                );
                if keys.is_positive() {
                    self.play_keys(ui, keys, color, false);
                }
            } else if let Some(instrument) = instrument {
                self.instrument(ui, body, track, &instrument, color);
            } else {
                strong(
                    &p,
                    body.center() - vec2(0., 38.),
                    Align2::CENTER_CENTER,
                    "Master output",
                    17.,
                    TEXT,
                );
                meter(
                    &p,
                    center(body.center().x, body.center().y, body.width() * 0.5, 23.),
                    self.peaks[MAX_TRACKS],
                    false,
                );
                text(
                    &p,
                    body.center() + vec2(0., 38.),
                    Align2::CENTER_CENTER,
                    fmt_db(self.p().master_db),
                    13.,
                    SOFT,
                );
            }
        } else if let Some(effect) = chain.get(fx - 1) {
            self.effect(ui, body, track, effect, fx - 1, color);
        }
    }
    fn power(&mut self, track: Id, fx: &Effect) {
        self.command(
            "Toggle insert",
            Edit::Effect {
                track,
                effect: fx.id,
                enabled: Some(!fx.enabled),
                params: None,
            },
        );
    }
    fn midi_input(&mut self, ui: &mut Ui, track: Id, rect: Rect) {
        let current = self.p().track(track).unwrap().midi_channel;
        let caption = if current == 0 {
            "MIDI · All".into()
        } else {
            format!("MIDI · Ch {current}")
        };
        let picker = button(
            ui,
            rect,
            ic::CARET_DOWN,
            &caption,
            false,
            "Choose external MIDI input channel",
        );
        popup(&picker, 212., |ui| {
            let mut selected = current;
            ui.spacing_mut().item_spacing = vec2(4., 4.);
            ui.add_space(2.);
            ui.label(RichText::new("MIDI input").strong().color(TEXT));
            for row in 0..=4 {
                ui.horizontal(|ui| {
                    let width = if row == 0 { 200. } else { 47. };
                    for column in 0..if row == 0 { 1 } else { 4 } {
                        let channel = if row == 0 {
                            0
                        } else {
                            (row - 1) * 4 + column + 1
                        };
                        let label = if channel == 0 {
                            "All channels".to_owned()
                        } else {
                            channel.to_string()
                        };
                        if ui
                            .add_sized([width, 26.], Button::selectable(channel == current, label))
                            .clicked()
                        {
                            selected = channel;
                            ui.close();
                        }
                    }
                });
            }
            if selected != current && !self.locked() {
                self.edit("MIDI input channel", |p| {
                    p.track_mut(track)?.midi_channel = selected;
                    Ok(())
                });
            }
        });
    }
    fn instrument(&mut self, ui: &mut Ui, r: Rect, track: Id, i: &Instrument, color: Color32) {
        if i.voice == Voice::Bus {
            self.bus_panel(ui, r, track);
            return;
        }
        let p = ui.painter().clone();
        let x = r.left() + 23.;
        let y = r.top() + 25.;
        icon(&p, pos2(x + 10., y), voice_icon(i.voice), 23., color);
        strong(
            &p,
            pos2(x + 34., y),
            Align2::LEFT_CENTER,
            i.voice.label(),
            15.,
            TEXT,
        );
        if i.voice == Voice::Audio {
            let t = self.p().track(track).unwrap();
            let armed = t.armed;
            let input = t.input;
            let pair = t.input_pair;
            let source = if self.audio.settings.input.is_empty() {
                "System input"
            } else {
                self.audio.settings.input.as_str()
            };
            label_fit(
                &p,
                box_at(x, y + 24., r.width() * 0.46, 30.),
                source,
                13.,
                SOFT,
                false,
            );
            meter(
                &p,
                box_at(x, y + 61., r.width() * 0.46, 14.),
                input.map(self.input_peaks[pair as usize]),
                false,
            );
            if button(
                ui,
                box_at(x, y + 94., 122., 29.),
                ic::RECORD,
                if armed { "Armed" } else { "Arm track" },
                armed,
                "Enable audio recording",
            )
            .clicked()
            {
                self.toggle_channel(track, 2);
            }
            if button(
                ui,
                box_at(x + 137., y + 94., 146., 29.),
                ic::HEADPHONES,
                if self.flags.monitor {
                    "Monitoring"
                } else {
                    "Monitor input"
                },
                self.flags.monitor,
                "Monitor on armed tracks · Use headphones",
            )
            .clicked()
            {
                self.monitor();
            }
            if button(
                ui,
                box_at(r.right() - 153., y - 15., 133., 30.),
                ic::GEAR_SIX,
                "Audio setup",
                false,
                "Select recording device",
            )
            .clicked()
            {
                self.settings();
            }
            if self.audio.settings.stereo && (!cfg!(target_arch = "wasm32") || pair == 0) {
                let area = box_at(r.right() - 248., y + 48., 235., 32.);
                let mut selected = input;
                #[cfg(not(target_arch = "wasm32"))]
                let mut selected_pair = pair;
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let first = self.audio.settings.channel + 1;
                    let available = self.audio.client.input_channels();
                    let label = |n: u8| {
                        let a = first + n as usize * 2;
                        if available == 2 * n as usize + 1 {
                            format!("Input {a}")
                        } else {
                            format!("Inputs {a}–{}", a + 1)
                        }
                    };
                    ui.scope_builder(
                        UiBuilder::new().max_rect(area.translate(vec2(0., -36.))),
                        |ui| {
                            ComboBox::from_id_salt(("input pair", track))
                                .width(215.)
                                .selected_text(label(pair))
                                .show_ui(ui, |ui| {
                                    for n in 0..MAX_INPUT_PAIRS as u8 {
                                        let enabled =
                                            available == 0 || (n as usize * 2) < available;
                                        ui.add_enabled_ui(enabled, |ui| {
                                            ui.selectable_value(&mut selected_pair, n, label(n));
                                        });
                                    }
                                });
                        },
                    );
                }
                #[cfg(target_arch = "wasm32")]
                let selected_pair = pair;
                ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut selected, Channels::Stereo, "Stereo");
                        ui.selectable_value(&mut selected, Channels::Left, "Left");
                        ui.selectable_value(&mut selected, Channels::Right, "Right");
                    });
                });
                if selected != input || pair != selected_pair {
                    self.edit("Record input", |p| {
                        let t = p.track_mut(track)?;
                        t.input = selected;
                        t.input_pair = selected_pair;
                        Ok(())
                    });
                }
            } else if pair != 0 || input == Channels::Right {
                if button(
                    ui,
                    box_at(r.right() - 248., y + 43., 221., 31.),
                    ic::MICROPHONE,
                    "Use current input",
                    false,
                    "Reset track input to the first available channel",
                )
                .clicked()
                {
                    self.edit("Reset input", |p| {
                        let t = p.track_mut(track)?;
                        t.input_pair = 0;
                        t.input = Channels::Stereo;
                        Ok(())
                    });
                }
            } else {
                label_fit(
                    &p,
                    box_at(r.right() - 283., y + 43., 265., 35.),
                    if cfg!(target_arch = "wasm32") {
                        "Enable Stereo pair to split inputs"
                    } else {
                        "Enable multichannel in Audio setup"
                    },
                    11.5,
                    SUB,
                    false,
                );
            }
            return;
        }
        let chooser = button(
            ui,
            box_at(x + 172., y - 14., 135., 28.),
            ic::CARET_DOWN,
            "Instrument",
            false,
            "Choose instrument",
        );
        popup(&chooser, 188., |ui| {
            for v in Voice::ALL
                .into_iter()
                .filter(|v| !matches!(v, Voice::Audio | Voice::Bus))
            {
                if menu(ui, voice_icon(v), v.label(), "") {
                    self.edit("Change instrument", |p| {
                        p.track_mut(track)?.instrument = Instrument::new(v);
                        Ok(())
                    });
                }
            }
        });
        self.midi_input(ui, track, box_at(r.right() - 314., y - 14., 126., 28.));
        let keyboard = button(
            ui,
            box_at(r.right() - 177., y - 14., 155., 28.),
            ic::KEYBOARD,
            if self.view.keyboard {
                "Keyboard on"
            } else {
                "Play with keys"
            },
            self.view.keyboard,
            "Toggle computer keyboard",
        );
        if keyboard.clicked() {
            self.view.keyboard = !self.view.keyboard;
            self.all_off();
        }
        let top = r.top() + 49.;
        let left = r.left() + 18.;
        let right = r.right() - 18.;
        let count = match i.voice {
            Voice::Drums => 3,
            Voice::Sampler => 2,
            _ => 4,
        };
        let play = (right - left) > 810. || count < 4;
        let param_width = if play {
            ((right - left) * 0.58).min(173. * count as f32)
        } else {
            right - left
        };
        let w = param_width / count as f32;
        let height = (r.height() - 99.).clamp(76., 151.);
        for (idx, (label, value, default)) in [
            ("Attack", i.attack, Instrument::new(i.voice).attack),
            ("Release", i.release, Instrument::new(i.voice).release),
            ("Tone", i.tone, Instrument::new(i.voice).tone),
            ("Detune", i.detune, Instrument::new(i.voice).detune),
        ]
        .into_iter()
        .take(count)
        .enumerate()
        {
            let max = [5., 10., 1., 1.][idx];
            let t = if idx < 2 { (value / max).sqrt() } else { value };
            let t0 = if idx < 2 {
                (default / max).sqrt()
            } else {
                default
            };
            let desc = if idx < 2 {
                format!("{:.0} ms", value * 1000.)
            } else {
                format!("{:.0}%", 100. * value)
            };
            let area = box_at(left + idx as f32 * w, top, w - 8., height);
            if let Some(t) = knob(ui, area, label, &desc, t, t0, color) {
                self.drag("Instrument parameter", |p| {
                    let ins = &mut p.track_mut(track)?.instrument;
                    match idx {
                        0 => ins.attack = t * t * max,
                        1 => ins.release = t * t * max,
                        2 => ins.tone = t,
                        _ => ins.detune = t,
                    }
                    Ok(())
                });
            }
        }
        if play {
            let keys = box_at(
                left + param_width + 8.,
                top,
                right - left - param_width - 8.,
                height,
            );
            self.play_keys(ui, keys, color, i.voice == Voice::Drums);
        }
        if i.voice == Voice::Sampler {
            let name = i
                .sample
                .and_then(|id| self.p().assets.get(&id))
                .map_or("Choose a sample", |s| &s.name);
            let area = box_at(left, r.bottom() - 40., 145., 29.);
            let edit = box_at(area.right() + 10., area.top(), 110., area.height());
            label_fit(
                &p,
                box_at(
                    edit.right() + 14.,
                    area.top(),
                    (r.right() - edit.right() - 195.).max(0.),
                    area.height(),
                ),
                name,
                12.,
                SOFT,
                false,
            );
            if button(
                ui,
                edit,
                ic::WAVEFORM,
                "Edit zone",
                false,
                "Trim, loop or reverse the source",
            )
            .clicked()
            {
                self.edit_zone(track, None);
            }
            if button(
                ui,
                area,
                ic::FILE_AUDIO,
                "Load sample",
                false,
                "Load audio as a pitched instrument",
            )
            .clicked()
            {
                self.import_sample(track, None, i.clone());
            }
            let mut root = i.root;
            if ui
                .put(
                    box_at(r.right() - 168., area.top(), 145., 30.),
                    DragValue::new(&mut root).prefix("Root  ").range(0..=127),
                )
                .changed()
            {
                self.drag("Sampler root", |p| {
                    p.track_mut(track)?.instrument.root = root;
                    Ok(())
                });
            }
        } else if r.height() > 174. {
            let drums = i.voice == Voice::Drums;
            let label = if drums {
                "New pattern"
            } else {
                "New MIDI clip"
            };
            let y = r.bottom() - 24.;
            if button(
                ui,
                center(left + 74., y, 148., 29.),
                ic::PLUS,
                label,
                false,
                "Create a clip at the playhead",
            )
            .clicked()
            {
                if drums {
                    self.view.drums.roll = false;
                }
                self.midi_at_cursor(track, if drums { 1. } else { 2. });
            }
            if drums
                && button(
                    ui,
                    box_at(left + 160., y - 14., 124., 29.),
                    ic::WAVEFORM,
                    "Edit pads",
                    false,
                    "Assign samples to drum pads",
                )
                .clicked()
            {
                self.edit_zone(track, Some(DRUM_KEYS[0]));
            }
            let inset = if drums { 298. } else { 165. };
            label_fit(
                &p,
                box_at(left + inset, y - 14., right - left - inset - 7., 28.),
                if drums {
                    "Play A S D F G H J K   ·   Right-click a pad to edit its sample"
                } else {
                    "Play with keys   ·   Z and X shift octaves   ·   Shift adds accents"
                },
                12.,
                SUB,
                false,
            );
        }
    }
    fn play_keys(&mut self, ui: &mut Ui, r: Rect, color: Color32, kit: bool) {
        let p = ui.painter().clone();
        let pads = ui
            .interact(r, ui.id().with("performance keys"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let pos = pads.interact_pointer_pos().filter(|pos| r.contains(*pos));
        let mut next = None;
        let mut velocity = 100;
        if kit {
            for (i, (key, note, name)) in drums::PAD.iter().enumerate() {
                let w = r.width() / 4.;
                let h = r.height() / 2.;
                let pad = box_at(
                    r.left() + w * (i % 4) as f32,
                    r.top() + h * (i / 4) as f32,
                    w,
                    h,
                )
                .shrink(2.);
                if pos.is_some_and(|x| pad.contains(x)) {
                    next = Some(*note);
                }
                let mapped = self
                    .p()
                    .track(self.view.track)
                    .ok()
                    .is_some_and(|t| t.instrument.pads.contains_key(note));
                let title = if mapped {
                    format!("Pad {:02}", i + 1)
                } else {
                    (*name).to_owned()
                };
                let active = self.key_down(*note);
                fill(
                    &p,
                    pad,
                    6,
                    if active {
                        color
                    } else if ui.rect_contains_pointer(pad) {
                        HOVER
                    } else {
                        BAR
                    },
                );
                if h >= 54. {
                    mono(
                        &p,
                        pad.center() - vec2(0., 10.),
                        Align2::CENTER_CENTER,
                        key.name(),
                        11.,
                        if active { INK } else { color },
                    );
                }
                strong(
                    &p,
                    pad.center() + vec2(0., if h >= 54. { 9. } else { 0. }),
                    Align2::CENTER_CENTER,
                    &title,
                    if w > 78. { 12.5 } else { 10. },
                    if active { INK } else { TEXT },
                );
            }
            if ui.input(|i| i.modifiers.shift) {
                velocity = 124;
            }
        } else {
            let root = (self.view.octave + 1) as u8 * 12;
            let count = if r.width() > 340. { 24 } else { 12 };
            let last = (root + count).min(127);
            let white = (root..=last).filter(|k| !dark_key(*k)).count();
            let width = r.width() / white as f32;
            for black in [false, true] {
                let mut x = r.left();
                for note in root..=last {
                    let is_black = dark_key(note);
                    let face = if is_black {
                        box_at(x - width * 0.31, r.top(), width * 0.62, r.height() * 0.61)
                    } else {
                        box_at(x + 0.6, r.top(), width - 1.2, r.height())
                    };
                    if !is_black {
                        x += width;
                    }
                    if is_black != black {
                        continue;
                    }
                    if let Some(at) = pos.filter(|at| face.contains(*at)) {
                        next = Some(note);
                        velocity =
                            (48. + 79. * ((at.y - face.top()) / face.height())).round() as u8;
                    }
                    let active = self.key_down(note);
                    let bg = if active {
                        color
                    } else if black {
                        PANEL
                    } else if ui.rect_contains_pointer(face) {
                        TEXT
                    } else {
                        rgb(0xc9d1dc)
                    };
                    fill(&p, face, 3, bg);
                    if black {
                        border(&p, face, 3, BG);
                    }
                    if note.is_multiple_of(12) {
                        strong(
                            &p,
                            face.center_bottom() - vec2(0., 14.),
                            Align2::CENTER_CENTER,
                            note_name(note),
                            11.,
                            INK,
                        );
                    }
                }
            }
        }
        if kit
            && pads.secondary_clicked()
            && let Some(key) = next
        {
            self.edit_zone(self.view.track, Some(key));
        } else if pads.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
            self.pointer_note(next, velocity);
        } else if pads.clicked()
            && self.pointer_key.is_none()
            && let Some(key) = next
        {
            self.preview(key, velocity);
        }
        if pads.hovered() {
            self.hint =
                "Click to play   ·   Drag across keys   ·   Arm this track to record".into();
        }
    }
    fn curve_button(&mut self, ui: &Ui, rect: Rect, target: Target, color: Color32) {
        let Target::Insert { track, .. } = target else {
            return;
        };
        let shown = self.view.automation == Some(target);
        let has_points = target.points(self.p(), track).is_ok_and(|c| !c.is_empty());
        if btn(
            ui,
            rect,
            ic::BEZIER_CURVE,
            "Show or hide automation for this control",
            shown,
        )
        .clicked()
        {
            self.view.automation = (!shown).then_some(target);
        }
        if has_points {
            ui.painter()
                .circle_filled(rect.right_top() - vec2(2., -3.), 2.5, color);
        }
    }
    fn sidechain(&mut self, ui: &mut Ui, r: Rect, track: Id, fx: &Effect) {
        let current = fx.sidechain.and_then(|id| self.p().track(id).ok());
        let name = current.map_or("Internal", |t| t.name.as_str());
        let color = current.map_or(SOFT, |t| CATALOG[t.color]);
        let response = hit(
            ui,
            r,
            ("sidechain", fx.id),
            "Compressor sidechain · After inserts, before volume and mute",
        );
        let p = ui.painter();
        fill(
            p,
            r,
            5,
            if response.hovered() {
                HOVER
            } else {
                mix(PANEL, color, 0.10)
            },
        );
        text(
            p,
            pos2(r.left() + 10., r.center().y),
            Align2::LEFT_CENTER,
            "Sidechain",
            12.,
            SOFT,
        );
        label_fit(
            p,
            box_at(r.left() + 81., r.top(), r.width() - 106., r.height()),
            name,
            12.,
            color,
            true,
        );
        icon(
            p,
            pos2(r.right() - 13., r.center().y),
            ic::CARET_DOWN,
            12.,
            color,
        );
        popup(&response, 238., |ui| {
            let mut selected = fx.sidechain;
            if menu(
                ui,
                if selected.is_none() {
                    ic::CHECK
                } else {
                    ic::WAVE_SINE
                },
                "Internal",
                "Self",
            ) {
                selected = None;
            }
            ui.separator();
            ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                for (i, t) in self.p().tracks.iter().enumerate() {
                    if self.p().can_sidechain(track, t.id)
                        && menu(
                            ui,
                            if fx.sidechain == Some(t.id) {
                                ic::CHECK
                            } else {
                                ic::WAVE_SINE
                            },
                            &t.name.chars().take(21).collect::<String>(),
                            &format!("{:02}", i + 1),
                        )
                    {
                        selected = Some(t.id);
                    }
                }
            });
            if selected != fx.sidechain {
                self.command(
                    "Compressor sidechain",
                    Edit::Sidechain {
                        track,
                        effect: fx.id,
                        source: selected,
                    },
                );
            }
        });
    }
    fn effect(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        track: Id,
        fx: &Effect,
        index: usize,
        color: Color32,
    ) {
        let n = self.p().fx(track).map_or(1, |chain| chain.len().max(1));
        let p = ui.painter().clone();
        let y = r.top() + 25.;
        if btn(
            ui,
            center(r.left() + 31., y, 30., 29.),
            ic::POWER,
            "Bypass effect",
            fx.enabled,
        )
        .clicked()
        {
            self.power(track, fx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let show_editor = fx.external.is_some() && self.rack.has_editor(fx.id);
        #[cfg(target_arch = "wasm32")]
        let show_editor = false;
        #[cfg(not(target_arch = "wasm32"))]
        let relink = !show_editor
            && fx.external.as_deref().is_some_and(|ext| {
                !self.rack.library.available(ext) || self.rack.issues.contains_key(&fx.id)
            });
        #[cfg(target_arch = "wasm32")]
        let relink = false;
        let keyed = fx.kind == FxKind::Compressor;
        if keyed {
            self.sidechain(ui, box_at(r.right() - 413., y - 14., 236., 28.), track, fx);
        }
        label_fit(
            &p,
            box_at(
                r.left() + 59.,
                y - 13.,
                r.width()
                    - if keyed {
                        482.
                    } else if show_editor || relink {
                        388.
                    } else {
                        275.
                    },
                26.,
            ),
            fx.name(),
            15.,
            TEXT,
            true,
        );
        #[cfg(not(target_arch = "wasm32"))]
        if relink
            && button(
                ui,
                box_at(r.right() - 298., y - 14., 120., 28.),
                ic::FOLDER_OPEN,
                "Relink…",
                false,
                "Find this plugin without losing settings or automation",
            )
            .clicked()
        {
            self.dialog = Some(Dialog::Relink {
                track,
                id: fx.id,
                all: true,
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        if show_editor
            && button(
                ui,
                box_at(r.right() - 298., y - 14., 120., 28.),
                ic::FADERS,
                "Open editor",
                false,
                "Open the plugin’s floating editor",
            )
            .clicked()
        {
            if self.locked() || self.file_busy() {
                self.notify("Finish the current operation before opening the editor");
            } else {
                let result = self.rack.open_editor(fx.id, fx.name());
                if self.check(result).is_some() {
                    self.dialog = Some(Dialog::PluginWindow {
                        track,
                        id: fx.id,
                        keep: false,
                    });
                }
            }
        }
        for (i, (glyph, label)) in [
            (ic::ARROW_UP, "Move up"),
            (ic::ARROW_DOWN, "Move down"),
            (ic::ARROW_COUNTER_CLOCKWISE, "Reset effect"),
            (ic::TRASH, "Remove effect"),
        ]
        .into_iter()
        .enumerate()
        {
            if (i < 2 && fx.is_instrument())
                || (i == 0
                    && (index == 0
                        || self
                            .p()
                            .fx(track)
                            .is_ok_and(|chain| chain[index - 1].is_instrument())))
                || (i == 1 && index + 1 >= n)
            {
                continue;
            }
            if btn(
                ui,
                center(r.right() - 147. + 39. * i as f32, y, 30., 28.),
                glyph,
                label,
                false,
            )
            .clicked()
            {
                match i {
                    0 | 1 => {
                        let to = if i == 0 {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(n - 1)
                        };
                        self.command(
                            "Reorder effect",
                            Edit::MoveEffect {
                                track,
                                effect: fx.id,
                                index: to,
                            },
                        );
                        self.view.fx_index = to + 1;
                    }
                    2 => {
                        self.command(
                            "Reset effect",
                            Edit::ResetEffect {
                                track,
                                effect: fx.id,
                            },
                        );
                    }
                    _ => {
                        self.command(
                            "Remove effect",
                            Edit::DeleteEffect {
                                track,
                                effect: fx.id,
                            },
                        );
                        self.view.fx_index = index;
                    }
                }
            }
        }
        let body = box_at(
            r.left() + 19.,
            r.top() + 51.,
            r.width() - 38.,
            r.height() - 62.,
        );
        if let Some(ext) = &fx.external {
            #[cfg(not(target_arch = "wasm32"))]
            let issue = self.rack.issues.get(&fx.id).cloned();
            #[cfg(target_arch = "wasm32")]
            let issue = Some("External plugins run in the desktop app".to_string());
            ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                ui.set_clip_rect(body);
                ScrollArea::vertical().id_salt(fx.id).show(ui, |ui| {
                    if let Some(issue) = issue {
                        ui.colored_label(AMBER, issue);
                    }
                    let control = ControlId::Knob(3);
                    let target = Target::Insert {
                        track,
                        effect: fx.id,
                        control,
                    };
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(25., 25.), Sense::hover());
                        self.curve_button(ui, r, target, color);
                        let mut mix = fx.value_at(3, self.beat());
                        if ui
                            .add(Slider::new(&mut mix, 0.0..=1.).text(if ext.instrument {
                                "Instrument level"
                            } else {
                                "Wet mix"
                            }))
                            .changed()
                        {
                            self.control_change(track, target, mix);
                        }
                    });
                    for par in &ext.params {
                        ui.push_id(par.id, |ui| {
                            ui.horizontal(|ui| {
                                let control = ControlId::Plugin(par.id);
                                let target = Target::Insert {
                                    track,
                                    effect: fx.id,
                                    control,
                                };
                                let (r, _) = ui.allocate_exact_size(vec2(25., 25.), Sense::hover());
                                if par.automatable {
                                    self.curve_button(ui, r, target, color);
                                }
                                let mut v = par.at(self.beat());
                                let mut slider =
                                    Slider::new(&mut v, par.min..=par.max).text(&par.name);
                                if par.stepped {
                                    slider = slider.integer();
                                }
                                if ui.add(slider).changed() {
                                    if par.automatable
                                        && (!par.automation.is_empty()
                                            || (self.view.automation.is_some()
                                                && self.view.touch_write))
                                    {
                                        self.control_change(track, target, par.normalized(v));
                                    } else {
                                        self.drag("Plugin parameter", |p| {
                                            Edit::PluginParameter {
                                                track,
                                                effect: fx.id,
                                                parameter: par.id,
                                                value: v,
                                            }
                                            .apply(p)
                                            .map(|_| ())
                                        });
                                    }
                                }
                            });
                        });
                    }
                });
            });
        } else {
            let w = body.width().min(740.) / 4.;
            for (i, label) in fx.kind.labels().into_iter().enumerate() {
                let area = box_at(
                    body.left() + w * i as f32,
                    body.top(),
                    w - 8.,
                    body.height().min(160.),
                );
                let target = Target::Insert {
                    track,
                    effect: fx.id,
                    control: ControlId::Knob(i as u8),
                };
                let v = fx.value_at(i, self.beat());
                let desc = parameter_text(fx.kind, i, v);
                if let Some(new) = knob(
                    ui,
                    area,
                    label,
                    &desc,
                    v,
                    fx.kind.defaults()[i],
                    if fx.enabled { color } else { SUB },
                ) {
                    self.control_change(track, target, new);
                }
                let rect = center(area.right() - 15., area.top() + 15., 25., 25.);
                self.curve_button(ui, rect, target, color);
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn load_plugin(&mut self, folder: bool, target: Option<(Id, Id, bool)>) {
        if self.locked() || self.file_busy() {
            self.notify("Finish the current operation before loading a plugin");
            return;
        }
        let picker = rfd::FileDialog::new();
        let selection = if folder {
            picker.pick_folder()
        } else {
            picker
                .add_filter("CLAP or VST3 plugin", &["clap", "vst3"])
                .pick_file()
        };
        let Some(path) = selection else {
            return;
        };
        let result = self.rack.library.load_trusted(&path);
        if let Some(list) = self.check(result) {
            self.reload = true;
            if let Some((track, effect, all)) = target {
                let result = self.rack.library.relink(
                    &mut self.session,
                    (track, effect),
                    &list,
                    all,
                    self.audio.client.rate,
                );
                if let Some(n) = self.check(result) {
                    self.notify(if n == 1 {
                        "Plugin relinked".into()
                    } else {
                        format!("{n} inserts relinked")
                    });
                }
                return;
            }
            let track = if self.view.master { 0 } else { self.view.track };
            if list.len() == 1 {
                let d = &list[0];
                if !self.p().fx(track).is_ok_and(|fx| {
                    fx.iter().any(|f| {
                        f.external
                            .as_ref()
                            .is_some_and(|ext| ext.path == d.path && ext.identifier == d.id)
                    })
                }) {
                    self.insert_plugin(track, d);
                }
            } else {
                self.notify(format!(
                    "Loaded {} plugins. Choose one from Add device.",
                    list.len()
                ));
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn insert_plugin(&mut self, track: Id, d: &crate::plugins::Descriptor) {
        let result = self.rack.library.inspect(d);
        if let Some(ext) = self.check(result)
            && let Some((id, i)) = self.edit("Insert plugin", |p| {
                let instrument = ext.instrument;
                let id = if instrument
                    && !p.tracks.iter().any(|t| {
                        t.id == track
                            && t.is_instrument()
                            && !t.effects.iter().any(Effect::is_instrument)
                    }) {
                    p.add_track(ext.name.clone(), Voice::Keys)
                } else {
                    track
                };
                let mut effect = Effect::new(p.id(), d.kind());
                effect.external = Some(Box::new(ext));
                let fx = p.fx_mut(id)?;
                let at = if instrument { 0 } else { fx.len() };
                fx.insert(at, effect);
                Ok((id, at + 1))
            })
        {
            if id != track {
                self.view.select_track(id);
                self.view.arrangement.scroll_to = id;
            }
            self.view.fx_index = i;
        }
    }
}
pub(super) fn parameter_text(kind: FxKind, i: usize, v: f32) -> String {
    use FxKind::*;
    match (kind, i) {
        (Equalizer, 0..=2) => fmt_db(v * 30. - 15.),
        (Compressor, 0) => fmt_db(-48. + 48. * v),
        (Compressor, 1) => format!("{:.1} : 1", 1. + v * 19.),
        (Compressor, 2) | (Limiter, 0) => fmt_db(v * 18.),
        (Drive, 2) => fmt_db(24. * v - 18.),
        (Limiter, 1) => fmt_db(-12. + 11.9 * v),
        (Limiter, 2) => format!("{:.0} ms", 12. + v * 490.),
        (Filter, 0) => format!("{:.0} Hz", 30. * 630f32.powf(v)),
        (Chorus, 0) => format!("{:.2} Hz", 0.08 + v * 3.8),
        (Delay, 0) => format!("{:.0} ms", 25. + v * 940.),
        _ => format!("{:.0} %", 100. * v),
    }
}
fn knob(
    ui: &Ui,
    r: Rect,
    label: &str,
    desc: &str,
    value: f32,
    default: f32,
    color: Color32,
) -> Option<f32> {
    let p = ui.painter();
    let response = ui
        .interact(
            r,
            ui.id().with(("device knob", label)),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(CursorIcon::ResizeVertical)
        .on_hover_text("Drag to adjust · Double-click to reset");
    fill(p, r, 7, if response.hovered() { RAISED } else { BAR });
    let radius = ((r.height() - 53.) / 2.).clamp(10., 32.);
    let pos = r.center();
    dial(p, pos, radius, value, color, false);
    strong(
        p,
        pos - vec2(0., radius + 14.),
        Align2::CENTER_CENTER,
        label,
        12.,
        TEXT,
    );
    mono(
        p,
        pos + vec2(0., radius + 13.),
        Align2::CENTER_CENTER,
        desc,
        12.,
        color,
    );
    if response.double_clicked() {
        Some(default)
    } else if response.dragged() {
        let delta = response.drag_delta();
        Some((value + (delta.x - delta.y) / 150.).clamp(0., 1.))
    } else {
        None
    }
}
