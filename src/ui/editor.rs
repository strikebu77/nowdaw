use super::*;
use dialogs::Name;
mod controllers;

#[derive(Clone, Copy)]
enum Drag {
    Notes { resize: bool },
    Draw { beat: f64, key: u8 },
    Box { origin: Pos2 },
    Velocity { index: usize },
    Pan,
}
pub(super) struct Editor {
    low: i16,
    rows: i16,
    start: f64,
    zoom: f64,
    drag: Option<Drag>,
    pub strength: f64,
    pub swing: f64,
    velocity: bool,
    lane: Option<Controller>,
    stroke: Option<ControlChange>,
    pub default_velocity: u8,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            low: 50,
            rows: 18,
            start: 0.,
            zoom: 1.,
            drag: None,
            strength: 1.,
            swing: 0.,
            velocity: true,
            lane: None,
            stroke: None,
            default_velocity: 96,
        }
    }
}
impl Editor {
    pub fn fit(&mut self, c: Option<&Clip>) {
        self.start = 0.;
        self.zoom = 1.;
        self.drag = None;
        self.stroke = None;
        let notes = c.map_or(&[][..], Clip::notes);
        let lo = notes.iter().map(|n| n.key).min().unwrap_or(53) as i16;
        let hi = notes.iter().map(|n| n.key).max().unwrap_or(67) as i16;
        self.rows = (hi - lo + 5).clamp(17, 30);
        self.low = ((hi + lo - self.rows + 1) / 2).clamp(0, 128 - self.rows);
    }
    pub fn cancel(&mut self) {
        self.drag = None;
        self.stroke = None;
    }
}
#[derive(Clone, Copy)]
struct Roll {
    r: Rect,
    low: i16,
    rows: i16,
    ppb: f32,
    start: f64,
    offset: f64,
}
impl Roll {
    fn x(self, beat: f64) -> f32 {
        self.r.left() + (beat - self.start - self.offset) as f32 * self.ppb
    }
    fn y(self, key: u8) -> f32 {
        self.r.bottom() - (key as i16 - self.low + 1) as f32 * self.h()
    }
    fn time(self, x: f32) -> f64 {
        self.start + ((x - self.r.left()) / self.ppb) as f64
    }
    fn key(self, y: f32) -> u8 {
        (self.low + ((self.r.bottom() - y) / self.h()).floor() as i16).clamp(0, 127) as u8
    }
    fn h(self) -> f32 {
        self.r.height() / self.rows as f32
    }
    fn note(self, n: Note) -> Rect {
        box_at(
            self.x(n.beat) + 0.4,
            self.y(n.key) + 0.7,
            (n.length as f32 * self.ppb - 1.).max(2.),
            (self.h() - 1.4).max(2.),
        )
    }
}
impl Studio {
    pub(super) fn dock(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        fill(&p, r, 0, PANEL);
        hline(&p, r.left(), r.right(), r.top(), RULE);
        let y = r.top() + 21.;
        let mut x = r.left() + 12.;
        let has_takes = self
            .p()
            .track(self.view.track)
            .is_ok_and(|t| !t.takes.is_empty());
        if self.view.pane == Pane::Takes && !has_takes {
            self.view.pane = Pane::Editor;
        }
        let pane = self.view.pane;
        let audio = self.selected().is_some_and(|c| !c.is_midi())
            || (self.selected().is_none()
                && self.p().track(self.view.track).is_ok_and(Track::is_audio));
        let drum_grid = self.is_kit() && !self.view.drums.roll;
        let bus = self.p().track(self.view.track).is_ok_and(Track::is_bus);
        let edit = if bus {
            ("Routing", ic::STACK)
        } else if audio {
            ("Audio Editor", ic::WAVEFORM)
        } else if drum_grid {
            ("Drum Grid", ic::GRID_FOUR)
        } else {
            ("Piano Roll", ic::PIANO_KEYS)
        };
        for (tab, label, glyph, width) in [
            (Pane::Editor, edit.0, edit.1, 125.),
            (Pane::Mixer, "Mixer", ic::FADERS, 93.),
            (Pane::Devices, "Devices", ic::PLUG, 106.),
            (Pane::Takes, "Takes", ic::STACK, 91.),
        ] {
            if tab == Pane::Takes && !has_takes {
                continue;
            }
            let area = box_at(x, y - 16., width, 32.);
            let active = pane == tab && !self.view.collapsed;
            let response = hit(ui, area, ("pane", label), label);
            let fg = if active {
                MINT
            } else if response.hovered() {
                TEXT
            } else {
                SUB
            };
            icon(&p, pos2(x + 15., y), glyph, 17., fg);
            strong(&p, pos2(x + 31., y), Align2::LEFT_CENTER, label, 12.7, fg);
            if active {
                fill(&p, box_at(x + 4., r.top() + 39., width - 16., 2.5), 1, MINT);
            }
            if response.clicked() {
                if active {
                    self.view.collapsed = true;
                } else {
                    self.view.pane(tab);
                }
            }
            x += width;
        }
        let right = r.right() - 22.;
        if btn(
            ui,
            center(right, y, 27., 26.),
            if self.view.collapsed {
                ic::CARET_UP
            } else {
                ic::CARET_DOWN
            },
            "Toggle lower panel · Tab",
            false,
        )
        .clicked()
        {
            self.view.collapsed = !self.view.collapsed;
        }
        if !self.view.collapsed {
            if btn(
                ui,
                center(right - 34., y, 27., 26.),
                ic::CORNERS_OUT,
                "Expand or restore panel",
                false,
            )
            .clicked()
            {
                self.view.bottom_height = if self.view.bottom_height > r.height() * 0.9 {
                    0.
                } else {
                    ui.max_rect().height() * 0.7
                };
            }
            if pane == Pane::Editor
                && let Some(c) = self.selected()
            {
                let (id, clip_name, is_midi) = (c.id, c.name.clone(), c.is_midi());
                let color = self.color();
                vline(&p, x + 5., y - 9., y + 9., RULE);
                p.circle_filled(pos2(x + 26., y), 4., color);
                let tools_right = right - if r.width() > 930. { 347. } else { 220. };
                let tools_width = if r.width() > 1080. { 119. } else { 30. };
                let end = if is_midi && !self.is_kit() {
                    tools_right - tools_width
                } else if drum_grid {
                    right - 318.
                } else if self.is_kit() {
                    tools_right - 33.
                } else {
                    right - 320.
                };
                let label = box_at(x + 38., y - 13., (end - x - 48.).clamp(20., 210.), 26.);
                label_fit(&p, label, &clip_name, 12.5, SOFT, true);
                if hit(ui, label, "clip name", "Rename clip").double_clicked() {
                    self.rename(Name::Clip(id));
                }
                if self.is_kit() {
                    let offset = if drum_grid {
                        127.
                    } else if r.width() > 930. {
                        362.
                    } else {
                        244.
                    };
                    if btn(
                        ui,
                        center(right - offset, y, 29., 27.),
                        if drum_grid {
                            ic::PIANO_KEYS
                        } else {
                            ic::GRID_FOUR
                        },
                        if drum_grid {
                            "Edit all notes in Piano Roll"
                        } else {
                            "Show Drum Grid"
                        },
                        false,
                    )
                    .clicked()
                    {
                        self.view.drums.roll = !self.view.drums.roll;
                    }
                } else if is_midi {
                    let rect = box_at(tools_right - tools_width, y - 13.5, tools_width, 27.);
                    let tip =
                        "MIDI tools · Scale guide, transpose, legato, velocity and humanize · T";
                    let response = if tools_width > 100. {
                        button(ui, rect, ic::MUSIC_NOTES, "MIDI tools", false, tip)
                    } else {
                        btn(ui, rect, ic::MUSIC_NOTES, tip, self.p().key.is_some())
                    };
                    if response.clicked() {
                        self.midi_tools();
                    }
                    if let Some(key) = self.p().key {
                        let space = box_at(
                            label.right() + 12.,
                            y - 13.,
                            rect.left() - label.right() - 20.,
                            26.,
                        );
                        if space.width() > 80. {
                            label_fit(
                                &p,
                                space,
                                &format!("{} {}", pitch_class(key.root), key.scale.label()),
                                12.,
                                MINT,
                                true,
                            );
                        }
                    }
                }
                if drum_grid {
                    self.drum_controls(ui, right, y, id);
                } else {
                    if is_midi {
                        if r.width() > 930. {
                            let quantize = button(
                                ui,
                                center(right - 284., y, 110., 27.),
                                ic::GRID_FOUR,
                                "Quantize",
                                false,
                                "Quantize notes · Q",
                            );
                            if quantize.clicked() {
                                self.quantize();
                            }
                        }
                        if btn(
                            ui,
                            center(right - 197., y, 28., 26.),
                            ic::EQUALIZER,
                            "Show or hide velocity and controller lanes",
                            self.view.editor.velocity,
                        )
                        .clicked()
                        {
                            self.view.editor.velocity = !self.view.editor.velocity;
                        }
                    } else if button(
                        ui,
                        center(right - 248., y, 133., 27.),
                        ic::WAVEFORM,
                        "Time & pitch",
                        false,
                        "Stretch this clip or shift pitch independently",
                    )
                    .clicked()
                    {
                        self.show_stretch(id);
                    }
                    for (offset, glyph, factor, tip) in [
                        (155., ic::MINUS, 0.8, "Zoom out in clip"),
                        (124., ic::PLUS, 1.25, "Zoom into clip"),
                    ] {
                        if btn(ui, center(right - offset, y, 26., 26.), glyph, tip, false).clicked()
                        {
                            self.view.editor.zoom =
                                (self.view.editor.zoom * factor).clamp(1., 128.);
                        }
                    }
                    if btn(
                        ui,
                        center(right - 88., y, 30., 26.),
                        ic::ARROWS_IN_SIMPLE,
                        "Fit clip",
                        false,
                    )
                    .clicked()
                    {
                        self.view.editor.fit(self.session.project().clip(id).ok());
                    }
                }
            }
        }
        hline(&p, r.left(), r.right(), r.top() + 41., LINE);
        let body = box_at(r.left(), r.top() + 42., r.width(), r.height() - 42.);
        if body.height() < 60. {
            return;
        }
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            match self.view.pane {
                Pane::Editor if bus => self.bus_panel(ui, body, self.view.track),
                Pane::Editor => self.editor(ui, body),
                Pane::Mixer => self.mixer(ui, body),
                Pane::Devices => self.devices(ui, body),
                Pane::Takes => self.take_lanes(ui, body),
            }
        });
    }
    fn editor(&mut self, ui: &mut Ui, r: Rect) {
        let Some(c) = self.selected().cloned() else {
            let audio = self.p().track(self.view.track).is_ok_and(Track::is_audio);
            let pos = r.center();
            let message = if audio {
                "Select an audio clip or import a recording"
            } else {
                "Select a clip or create a MIDI region"
            };
            text(
                ui.painter(),
                pos - vec2(0., 19.),
                Align2::CENTER_CENTER,
                message,
                14.,
                SOFT,
            );
            if button(
                ui,
                center(pos.x, pos.y + 20., 154., 31.),
                ic::PLUS,
                if audio {
                    "Import audio"
                } else {
                    "New MIDI clip"
                },
                true,
                "Add clip",
            )
            .clicked()
            {
                if audio {
                    self.import_dialog();
                } else {
                    if self.view.track == 0 {
                        self.new_track(Voice::Keys);
                    }
                    self.midi_at_cursor(self.view.track, 2.);
                }
            }
            return;
        };
        if self.is_kit() && !self.view.drums.roll {
            self.drum_grid(ui, r, &c);
            return;
        }
        let w = if c.is_midi() {
            self.header_width - 52.
        } else {
            self.header_width
        };
        let side = box_at(r.left(), r.top(), w, r.height());
        self.clip_controls(ui, side, &c);
        let body = Rect::from_min_max(side.right_top(), r.right_bottom());
        if c.is_midi() {
            self.piano_roll(ui, body, &c);
        } else {
            self.audio_editor(ui, body, &c);
        }
    }
    fn clip_controls(&mut self, ui: &mut Ui, r: Rect, c: &Clip) {
        let p = ui.painter().clone();
        fill(&p, r, 0, rgb(0x1c1f26));
        vline(&p, r.right() - 1., r.top(), r.bottom(), LINE);
        let id = c.id;
        let midi = c.is_midi();
        let x = r.left() + 15.;
        let y = r.top() + 20.;
        strong(&p, pos2(x, y), Align2::LEFT_CENTER, "Clip", 13., TEXT);
        let name = hit(
            ui,
            box_at(x + 40., y - 10., r.width() - 70., 20.),
            "rename clip",
            "Rename clip",
        );
        label_fit(&p, name.rect, &c.name, 11.8, self.color(), false);
        if name.clicked() {
            self.rename(Name::Clip(id));
        }
        let gap = ((r.height() - 40.) / 6.).clamp(25., 34.);
        for (idx, (label, value)) in [
            ("Start", format!("{:.2}", self.p().bars().number(c.beat))),
            (
                "Length",
                format!(
                    "{:.2} bars",
                    self.p().bars().number(c.end()) - self.p().bars().number(c.beat)
                ),
            ),
            ("Gain", fmt_db(c.gain_db)),
            ("Transpose", format!("{:+} st", c.transpose)),
        ]
        .into_iter()
        .enumerate()
        {
            let y = y + 5. + (idx + 1) as f32 * gap;
            text(&p, pos2(x, y), Align2::LEFT_CENTER, label, 11.5, SOFT);
            let value_box = box_at(r.right() - 89., y - 11., 75., 22.);
            let resp = ui
                .interact(
                    value_box,
                    ui.id().with(("clip input", id, idx)),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::ResizeVertical)
                .on_hover_text("Drag to adjust · Double-click for exact values");
            fill(&p, value_box, 4, if resp.hovered() { HOVER } else { BG });
            text(
                &p,
                value_box.center(),
                Align2::CENTER_CENTER,
                value,
                11.5,
                TEXT,
            );
            if resp.double_clicked() {
                self.clip_settings(id);
            } else if resp.dragged() {
                let diff = resp.total_drag_delta().unwrap_or_default();
                let d = (diff.x - diff.y) as f64;
                let step = if self.view.snap { self.view.grid } else { 0.01 };
                self.drag("Change clip", |p| {
                    let (timeline, c) = p.timed_clip(id)?;
                    match idx {
                        0 => c.relocate((c.beat + step * (d / 4.).round()).max(0.), timeline),
                        1 => c.trim(
                            c.beat,
                            (c.end() + step * (d / 4.).round()).max(c.beat + 0.01),
                            timeline,
                        )?,
                        2 => c.gain_db = (c.gain_db + d as f32 / 4.).clamp(-90., 24.),
                        _ => {
                            c.transpose =
                                (c.transpose as f64 + (d / 4.).round()).clamp(-48., 48.) as i8
                        }
                    }
                    Ok(())
                });
            }
        }
        let y = y + 6. + gap * 5.;
        if y + 10. < r.bottom() {
            if midi {
                text(&p, pos2(x, y), Align2::LEFT_CENTER, "Velocity", 11.5, SOFT);
                let ids = self.view.notes.clone();
                let value = ids
                    .first()
                    .and_then(|i| c.notes().get(*i))
                    .map_or(self.view.editor.default_velocity, |n| n.velocity);
                let rr = box_at(r.right() - 89., y - 11., 75., 22.);
                let vel = ui
                    .interact(rr, ui.id().with("note velocity"), Sense::drag())
                    .on_hover_cursor(CursorIcon::ResizeVertical)
                    .on_hover_text("Drag to adjust selected notes or default velocity");
                fill(&p, rr, 4, if vel.hovered() { HOVER } else { BG });
                text(&p, rr.center(), Align2::CENTER_CENTER, value, 11.5, TEXT);
                if vel.dragged() {
                    let v = (value as f32 - vel.drag_delta().y + vel.drag_delta().x).clamp(1., 127.)
                        as u8;
                    self.view.editor.default_velocity = v;
                    if !ids.is_empty() {
                        self.drag("Set velocity", |p| {
                            let notes = p.clip_mut(id)?.notes_mut()?;
                            for i in ids {
                                if let Some(n) = notes.get_mut(i) {
                                    n.velocity = v;
                                }
                            }
                            Ok(())
                        });
                    }
                }
            } else if button(
                ui,
                box_at(x, y - 11., r.width() - 30., 24.),
                ic::ARROWS_LEFT_RIGHT,
                "Reverse audio",
                false,
                "Reverse audio",
            )
            .clicked()
            {
                self.edit("Reverse audio", |p| {
                    let (timeline, c) = p.timed_clip(id)?;
                    c.reverse(timeline)
                });
            }
        }
        if y + gap + 11. < r.bottom() {
            let control = hit(
                ui,
                box_at(x, y + gap - 11., r.width() - 30., 22.),
                "clip settings",
                "Clip and quantization settings",
            );
            icon(
                &p,
                pos2(x + 7., y + gap),
                ic::SLIDERS_HORIZONTAL,
                14.,
                if control.hovered() { MINT } else { SUB },
            );
            text(
                &p,
                pos2(x + 22., y + gap),
                Align2::LEFT_CENTER,
                "Clip settings",
                11.5,
                if control.hovered() { MINT } else { SUB },
            );
            if control.clicked() {
                self.clip_settings(id);
            }
        }
    }
    fn piano_roll(&mut self, ui: &mut Ui, r: Rect, c: &Clip) {
        let p = ui.painter().clone();
        let color = self.color();
        let left = r.left() + 52.;
        let ruler = box_at(left, r.top(), r.right() - left, 23.);
        let velocity = if self.view.editor.velocity && r.height() >= 165. {
            if self.view.editor.lane.is_some() {
                (r.height() * 0.32).clamp(50., 110.)
            } else {
                (r.height() * 0.2).clamp(34., 62.)
            }
        } else {
            0.
        };
        let body = Rect::from_min_max(ruler.left_bottom(), r.right_bottom() - vec2(0., velocity));
        let keys = box_at(r.left(), body.top(), 52., body.height());
        let vel = box_at(left, body.bottom(), body.width(), velocity);
        let editor = &mut self.view.editor;
        if let Some(pos) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|pos| r.contains(*pos))
            && self.dialog.is_none()
            && !Popup::is_any_open(ui.ctx())
        {
            let (delta, zoom, modifiers) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
            editor.start -= delta.x as f64 * c.length / editor.zoom / body.width().max(1.) as f64;
            if zoom != 1. || modifiers.alt {
                let anchor = ((pos.x - body.left()) / body.width()).clamp(0., 1.) as f64;
                let old = editor.zoom;
                editor.zoom = (old * zoom as f64 * (1. - delta.y as f64 * 0.006)).clamp(1., 128.);
                editor.start += (c.length / old - c.length / editor.zoom) * anchor;
            } else if delta.y.abs() > 0.05 {
                let value = ui.data_mut(|d| {
                    let id = ui.id().with("roll wheel");
                    let v = d.get_temp::<f32>(id).unwrap_or_default() - delta.y / 13.;
                    d.insert_temp(id, v.fract());
                    v.trunc() as i16
                });
                editor.low = (editor.low + value).clamp(0, 128 - editor.rows);
            }
            self.hint="Double-click to add a note   ·   Drag the right edge to resize   ·   Right-click to remove".into();
        }
        let visible = c.length / editor.zoom;
        editor.start = editor.start.clamp(0., (c.length - visible).max(0.));
        let g = Roll {
            r: body,
            low: editor.low,
            rows: editor.rows,
            ppb: body.width() / visible as f32,
            start: editor.start,
            offset: c.offset(),
        };
        fill(&p, r, 0, BG);
        fill(&p, ruler, 0, BAR);
        let notes = p.with_clip_rect(body);
        let keys_p = p.with_clip_rect(keys);
        let guide = self.p().key.filter(|_| !self.is_kit());
        for k in g.low..(g.low + g.rows) {
            let key = k as u8;
            let y = g.y(key);
            let h = g.h();
            let pitch = key as i16 + c.transpose as i16;
            let in_range = (0..=127).contains(&pitch);
            let black = dark_key(pitch.rem_euclid(12) as u8);
            let audible = pitch.clamp(0, 127) as u8;
            let played = in_range && self.key_down(audible);
            let tonic = in_range && guide.is_some_and(|s| s.root == audible % 12);
            let in_scale = in_range && guide.is_some_and(|s| s.contains(audible));
            fill(
                &notes,
                box_at(body.left(), y, body.width(), h),
                0,
                if played {
                    mix(BAR, color, 0.14)
                } else if tonic {
                    mix(BAR, color, 0.12)
                } else if in_scale {
                    mix(BAR, color, 0.04)
                } else if guide.is_some() {
                    rgb(0x11151b)
                } else if black {
                    rgb(0x171a20)
                } else {
                    rgb(0x1e2128)
                },
            );
            hline(
                &notes,
                body.left(),
                body.right(),
                y + h - 1.,
                if in_range && audible.is_multiple_of(12) {
                    RULE
                } else {
                    rgb(0x17191e)
                },
            );
            let face = if played {
                color
            } else if black {
                rgb(0x333743)
            } else {
                rgb(0xc2c7d0)
            };
            let key_r = box_at(keys.left() + 1., y, keys.width() - 2., h);
            fill(&keys_p, key_r, 0, face);
            hline(
                &keys_p,
                key_r.left(),
                key_r.right(),
                y + h - 1.,
                if black { LINE } else { rgb(0x7d8593) },
            );
            if in_scale {
                let w = if tonic { 6. } else { 3. };
                fill(
                    &keys_p,
                    box_at(keys.left() + 1., y, w, (h - 1.).max(1.)),
                    0,
                    if tonic { color } else { mix(face, color, 0.62) },
                );
            }
            if (tonic || (guide.is_none() && in_range && audible.is_multiple_of(12))) && h >= 8. {
                strong(
                    &keys_p,
                    pos2(keys.right() - 7., y + h / 2.),
                    Align2::RIGHT_CENTER,
                    note_name(audible),
                    h.min(10.),
                    if black && !played { TEXT } else { INK },
                );
            }
        }
        let key_response = ui
            .interact(keys, ui.id().with("piano keys"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let next = if key_response.is_pointer_button_down_on() {
            key_response
                .interact_pointer_pos()
                .map(|p| (g.key(p.y) as i16 + c.transpose as i16).clamp(0, 127) as u8)
        } else {
            None
        };
        self.pointer_note(next, 100);
        let oct = box_at(r.left(), r.top(), keys.width(), 23.);
        for (i, (glyph, dir)) in [(ic::MINUS, 1i16), (ic::PLUS, -1)].into_iter().enumerate() {
            let response = btn(
                ui,
                center(oct.left() + 13. + 26. * i as f32, oct.center().y, 21., 20.),
                glyph,
                "Vertical zoom",
                false,
            );
            if response.clicked() {
                let e = &mut self.view.editor;
                let rows = (e.rows + dir * 3).clamp(9, 60);
                e.low = (e.low + (e.rows - rows) / 2).clamp(0, 128 - rows);
                e.rows = rows;
            }
        }
        if velocity > 0. {
            fill(&p, vel, 0, rgb(0x16191f));
            self.controller_menu(ui, c, box_at(r.left(), vel.top(), 52., velocity));
            hline(&p, r.left(), r.right(), vel.top(), LINE);
        }
        let tick_p = p.with_clip_rect(Rect::from_min_max(ruler.left_top(), r.right_bottom()));
        let mut step = self.view.grid;
        while step * (g.ppb as f64) < 7. {
            step *= 2.;
        }
        if !self.view.bar_grid {
            let mut beat = (g.start / step).floor() * step;
            while beat < g.start + visible {
                let x = g.x(beat + g.offset);
                vline(&tick_p, x, ruler.bottom(), r.bottom(), rgb(0x252932));
                beat += step;
            }
        }
        let start = c.beat + g.start;
        guides::lines(
            self.p().bars(),
            start,
            start + visible,
            g.ppb,
            10.,
            false,
            |line| {
                let x = g.x(line.beat - c.beat + g.offset);
                let down = line.pulse == 1;
                let col = if down { rgb(0x414652) } else { rgb(0x343843) };
                vline(&tick_p, x, ruler.bottom(), r.bottom(), col);
                if (down && line.room >= 21.) || line.room >= 55. {
                    let label = if down {
                        line.bar.to_string()
                    } else {
                        format!("{}.{}", line.bar, line.pulse)
                    };
                    mono(
                        &tick_p,
                        pos2(x + 5., ruler.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        10.5,
                        if line.change.is_some() {
                            MINT
                        } else if down {
                            TEXT
                        } else {
                            SUB
                        },
                    );
                    vline(&tick_p, x, ruler.bottom() - 6., ruler.bottom(), DIM);
                }
            },
        );
        let ruler_hit = ui
            .interact(ruler, ui.id().with("roll seek"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        if ruler_hit.is_pointer_button_down_on()
            && let Some(pos) = ruler_hit.interact_pointer_pos()
        {
            self.seek(self.snap_song(c.beat + g.time(pos.x)));
        }
        for (i, n) in c.notes().iter().enumerate() {
            let selected = self.view.notes.contains(&i);
            let note = g.note(*n);
            let col = if selected {
                TEXT
            } else {
                mix(PANEL, color, 0.62 + 0.38 * n.velocity as f32 / 127.)
            };
            if note.intersects(body) {
                fill(&notes, note, 2, col);
                if note.height() > 10. && note.width() > 30. {
                    strong(
                        &notes,
                        pos2(note.left() + 5., note.center().y),
                        Align2::LEFT_CENTER,
                        note_name((n.key as i16 + c.transpose as i16).clamp(0, 127) as u8),
                        9.2,
                        INK,
                    );
                }
            }
            if velocity > 0.
                && self.view.editor.lane.is_none()
                && vel.x_range().contains(note.left())
            {
                let y = vel.bottom() - 4. - (vel.height() - 10.) * n.velocity as f32 / 127.;
                let x = note.left() + 2.;
                fill(&p, box_at(x - 1., y, 2., vel.bottom() - 4. - y), 1, col);
                p.circle_filled(pos2(x, y), 2.6, col);
            }
        }
        self.note_input(ui, c, g, vel);
        let pos = g.x(self.beat() - c.beat + g.offset);
        if (body.left()..=body.right()).contains(&pos) && (c.beat..=c.end()).contains(&self.beat())
        {
            playhead(
                &tick_p,
                pos,
                ruler.top() + 1.,
                r.bottom(),
                if self.locked() { RED } else { TEXT },
            );
        }
    }
}
impl Studio {
    fn note_input(&mut self, ui: &mut Ui, c: &Clip, g: Roll, vel: Rect) {
        let response = ui.interact(g.r, ui.id().with("notes"), Sense::click_and_drag());
        let id = c.id;
        let mods = ui.input(|i| i.modifiers);
        let guide = self.p().key.filter(|k| k.snap && !self.is_kit());
        let draw_key = |y| guide.map_or(g.key(y), |k| k.snap_key(g.key(y), c.transpose));
        let audition = |key: u8| (key as i16 + c.transpose as i16).clamp(0, 127) as u8;
        let hit = |pos: Pos2| {
            c.notes()
                .iter()
                .enumerate()
                .rev()
                .find(|(_, n)| g.note(**n).expand2(vec2(0., 0.7)).contains(pos))
                .map(|(i, _)| i)
        };
        if response.hovered()
            && let Some(pos) = response.hover_pos()
        {
            let pointer = if let Some(i) = hit(pos) {
                if pos.x > g.note(c.notes()[i]).right() - 6. {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::Grab
                }
            } else if self.view.tool == Tool::Draw {
                CursorIcon::Crosshair
            } else {
                CursorIcon::Default
            };
            ui.ctx().set_cursor_icon(pointer);
        }
        let step = if self.view.snap { self.view.grid } else { 0.02 };
        let at = |pos: Pos2| {
            ((g.time(pos.x) / step + 1e-6).floor() * step).clamp(0., (c.length - MIN_BEAT).max(0.))
        };
        if (response.clicked() || response.secondary_clicked())
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.view.focus = Focus::Notes;
            if let Some(i) = hit(pos) {
                let n = c.notes()[i];
                if response.secondary_clicked() || self.view.tool == Tool::Erase {
                    self.edit("Remove note", |p| {
                        p.clip_mut(id)?.notes_mut()?.remove(i);
                        Ok(())
                    });
                    self.view.notes.clear();
                } else if self.view.tool == Tool::Split {
                    let cut = at(pos) + g.offset;
                    if cut >= n.beat + MIN_BEAT && cut <= n.end() - MIN_BEAT {
                        self.edit("Split note", |p| {
                            let notes = p.clip_mut(id)?.notes_mut()?;
                            notes[i].length = cut - n.beat;
                            notes.push(Note {
                                beat: cut,
                                length: n.end() - cut,
                                ..n
                            });
                            Ok(())
                        });
                    }
                } else {
                    if !mods.shift && !mods.command {
                        self.view.notes.clear();
                    }
                    if !self.view.notes.insert(i) {
                        self.view.notes.remove(&i);
                    }
                    self.preview(audition(n.key), n.velocity);
                }
            } else if response.double_clicked() || self.view.tool == Tool::Draw {
                let key = draw_key(pos.y);
                let beat = at(pos);
                let len = self.view.grid.min(c.length - beat).max(MIN_BEAT);
                let n = Note {
                    key,
                    beat: (beat + g.offset).max(0.),
                    length: len,
                    velocity: self.view.editor.default_velocity,
                };
                if self
                    .edit("Add note", |p| {
                        p.clip_mut(id)?.notes_mut()?.push(n);
                        Ok(())
                    })
                    .is_some()
                {
                    self.view.notes = BTreeSet::from([c.notes().len()]);
                    self.preview(audition(key), n.velocity);
                }
            } else {
                self.view.notes.clear();
            }
        }
        if response.drag_started() {
            let Some(from) = ui.input(|i| i.pointer.press_origin()) else {
                return;
            };
            self.view.focus = Focus::Notes;
            self.view.editor.drag = Some(if mods.alt {
                Drag::Pan
            } else if let Some(i) = hit(from) {
                if !self.view.notes.contains(&i) {
                    if !mods.shift {
                        self.view.notes.clear();
                    }
                    self.view.notes.insert(i);
                }
                let rect = g.note(c.notes()[i]);
                Drag::Notes {
                    resize: from.x >= rect.right() - (rect.width() * 0.32).min(7.),
                }
            } else if self.view.tool == Tool::Draw {
                self.view.notes.clear();
                Drag::Draw {
                    beat: at(from),
                    key: draw_key(from.y),
                }
            } else {
                Drag::Box { origin: from }
            });
        }
        if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let delta = response.total_drag_delta().unwrap_or_default();
            match self.view.editor.drag {
                Some(Drag::Pan) => {
                    self.view.editor.start = (self.view.editor.start
                        - response.drag_delta().x as f64 / g.ppb as f64)
                        .max(0.);
                }
                Some(Drag::Box { origin }) => {
                    let r = Rect::from_two_pos(origin, pos);
                    self.view.notes = c
                        .notes()
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| g.note(*n).intersects(r).then_some(i))
                        .collect();
                    let p = ui.painter().with_clip_rect(g.r);
                    fill(&p, r, 2, tint(MINT, 28));
                    border(&p, r, 2, MINT);
                }
                Some(Drag::Notes { resize }) => {
                    let ids = self.view.notes.clone();
                    let delta_time = self.view.snap(delta.x as f64 / g.ppb as f64);
                    let shift = (-delta.y / g.h()).round() as i16;
                    self.drag(if resize { "Resize notes" } else { "Move notes" }, |p| {
                        let notes = p.clip_mut(id)?.notes_mut()?;
                        let mut dx = delta_time;
                        let mut dy = shift;
                        for &i in &ids {
                            let n = *notes.get(i).context("note not found")?;
                            dx = if resize {
                                dx.max(MIN_BEAT - n.length)
                                    .min((g.offset + c.length - n.end()).max(0.))
                            } else {
                                dx.max((g.offset.max(0.) - n.beat).min(0.))
                                    .min((g.offset + c.length - n.end()).max(0.))
                            };
                            dy = dy.clamp(-(n.key as i16), 127 - n.key as i16);
                        }
                        for i in ids {
                            let n = &mut notes[i];
                            if resize {
                                n.length = (n.length + dx).max(MIN_BEAT);
                            } else {
                                n.beat = (n.beat + dx).max(0.);
                                n.key = (n.key as i16 + dy) as u8;
                            }
                        }
                        Ok(())
                    });
                }
                Some(Drag::Draw { beat, key }) => {
                    let end = at(pos);
                    let n = Note {
                        beat: (beat.min(end) + g.offset).max(0.),
                        length: ((beat - end).abs() + step)
                            .min(c.length - beat.min(end))
                            .max(MIN_BEAT),
                        key,
                        velocity: self.view.editor.default_velocity,
                    };
                    self.drag("Draw note", |p| {
                        p.clip_mut(id)?.notes_mut()?.push(n);
                        Ok(())
                    });
                    if let Some(last) = self.selected().and_then(|c| c.notes().len().checked_sub(1))
                    {
                        self.view.notes = BTreeSet::from([last]);
                    }
                }
                _ => (),
            }
        }
        if response.drag_stopped() {
            self.view.editor.drag = None;
        }
        if vel.height() > 0.
            && let Some(lane) = self.view.editor.lane
        {
            self.controller_lane(ui, c, g, vel, lane);
        } else if vel.height() > 0. {
            let v = ui
                .interact(vel, ui.id().with("velocities"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeVertical);
            if v.hovered() {
                self.hint =
                    "Drag a velocity handle   ·   Select a chord to adjust multiple notes".into();
            }
            if (v.drag_started() || v.clicked())
                && let Some(pos) = ui
                    .input(|i| i.pointer.press_origin())
                    .or(v.interact_pointer_pos())
                && let Some((index, _)) = c.notes().iter().enumerate().min_by(|(_, a), (_, b)| {
                    let dist = |n: &Note| {
                        let y = vel.bottom() - 4. - (vel.height() - 10.) * n.velocity as f32 / 127.;
                        (g.x(n.beat) + 2. - pos.x).abs() * 6. + (y - pos.y).abs()
                    };
                    dist(a).total_cmp(&dist(b))
                })
            {
                self.view.focus = Focus::Notes;
                if !self.view.notes.contains(&index) {
                    self.view.notes = BTreeSet::from([index]);
                }
                self.view.editor.drag = Some(Drag::Velocity { index });
            }
            if (v.dragged() || v.clicked())
                && let Some(pos) = v.interact_pointer_pos()
                && let Some(Drag::Velocity { index }) = self.view.editor.drag
            {
                let amplitude = ((vel.bottom() - 4. - pos.y) / (vel.height() - 10.) * 127.)
                    .round()
                    .clamp(1., 127.) as i16;
                let selection = self.view.notes.clone();
                self.drag("Note velocity", |p| {
                    let notes = p.clip_mut(id)?.notes_mut()?;
                    let difference =
                        amplitude - notes.get(index).context("note not found")?.velocity as i16;
                    for i in selection {
                        if let Some(n) = notes.get_mut(i) {
                            n.velocity = (n.velocity as i16 + difference).clamp(1, 127) as u8;
                        }
                    }
                    Ok(())
                });
            }
            if v.drag_stopped() {
                self.view.editor.drag = None;
            }
        }
    }
    fn audio_editor(&mut self, ui: &mut Ui, r: Rect, c: &Clip) {
        let p = ui.painter().clone();
        let col = self.color();
        let editor = &mut self.view.editor;
        let span = c.length / editor.zoom;
        if r.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or_default()) {
            let delta = ui.input(|i| i.smooth_scroll_delta);
            editor.start -= (delta.x + delta.y) as f64 * span / r.width() as f64;
            self.hint =
                "Click to seek   ·   Drag top handles to fade   ·   Double-click to split".into();
        }
        editor.start = editor.start.clamp(0., (c.length - span).max(0.));
        let ppb = r.width() / span as f32;
        let origin = r.left() - editor.start as f32 * ppb;
        let title = box_at(r.left(), r.top(), r.width(), 25.);
        let wave = Rect::from_min_max(title.left_bottom(), r.right_bottom());
        let bp = p.with_clip_rect(wave);
        let all = box_at(
            origin,
            wave.top() + 5.,
            c.length as f32 * ppb,
            wave.height() - 10.,
        );
        fill(&p, title, 0, BAR);
        fill(&bp, wave, 0, mix(BG, col, 0.07));
        let start = c.beat + self.view.editor.start;
        guides::lines(
            self.p().bars(),
            start,
            start + span,
            ppb,
            55.,
            false,
            |line| {
                let x = origin + (line.beat - c.beat) as f32 * ppb;
                vline(&bp, x, wave.top(), wave.bottom(), RULE);
                if line.room > 28. {
                    mono(
                        &p.with_clip_rect(title),
                        pos2(x + 5., title.center().y),
                        Align2::LEFT_CENTER,
                        format!("{}.{}", line.bar, line.pulse),
                        11.,
                        if line.change.is_some() { MINT } else { SOFT },
                    );
                }
            },
        );
        arrange::waveform(&bp, all, c, self.p(), col);
        let click = ui.interact(
            r,
            ui.id().with("audio clip editor"),
            Sense::click_and_drag(),
        );
        if let Some(pos) = click.interact_pointer_pos() {
            let time = c.beat + ((pos.x - origin) / ppb) as f64;
            if click.double_clicked() {
                self.split(self.snap_song(time));
            } else if click.clicked() || click.dragged() {
                self.seek(time);
            }
        }
        for i in 0..2 {
            let base = if i == 0 { all.left() } else { all.right() };
            let dir = if i == 0 { 1. } else { -1. };
            let (extent, _, _) = c.fade_line(i);
            let x = base + dir * ppb * extent as f32;
            crossfade::draw_fade(&bp, c, i, all, 1.6, 175);
            if x < wave.left() - 2. || x > wave.right() + 2. {
                continue;
            }
            let handle = center(
                x.clamp(wave.left() + 7., wave.right() - 7.),
                all.top() + 6.,
                14.,
                14.,
            );
            let fade = ui
                .interact(handle, ui.id().with(("fade", i)), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            fill(
                &bp,
                handle.shrink(2.),
                3,
                if fade.hovered() { MINT } else { TEXT },
            );
            if fade.dragged()
                && let Some(pos) = fade.interact_pointer_pos()
            {
                let length = ((pos.x - base) * dir / ppb) as f64;
                self.drag("Adjust fade", |p| {
                    p.clip_mut(c.id)?.set_fade(i, length);
                    Ok(())
                });
            }
        }
        let x = origin + (self.beat() - c.beat) as f32 * ppb;
        if (r.left()..=r.right()).contains(&x) {
            playhead(&p.with_clip_rect(r), x, r.top(), r.bottom(), TEXT);
        }
    }
}
