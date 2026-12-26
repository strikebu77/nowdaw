use super::*;

pub(in crate::ui) struct Draft {
    track: Id,
    key: Option<u8>,
    instrument: Instrument,
    drag_right: Option<bool>,
}
impl Draft {
    fn current(&self) -> Option<DrumPad> {
        self.instrument
            .mapping(self.key.unwrap_or(self.instrument.root))
    }
    fn set(&mut self, pad: Option<DrumPad>) {
        if let Some(key) = self.key {
            if let Some(pad) = pad {
                self.instrument.pads.insert(key, pad);
            } else {
                self.instrument.pads.remove(&key);
            }
        } else {
            self.instrument.sample = pad.map(|p| p.asset);
            self.instrument.zone = pad.map_or_else(SampleZone::default, |s| s.zone);
        }
    }
}

fn waveform(
    ui: &mut Ui,
    sample: &Sample,
    zone: &mut SampleZone,
    edge: &mut Option<bool>,
    cursor: Option<f64>,
) {
    let (outer, hit) =
        ui.allocate_exact_size(vec2(ui.available_width(), 109.), Sense::click_and_drag());
    let p = ui.painter();
    fill(p, outer, 5, BG);
    let r = outer.shrink2(vec2(8., 6.));
    let n = sample.frames.len();
    let x = |frame: f64| r.left() + r.width() * (frame / n as f64) as f32;
    let mut end = zone.end_frame(sample);
    let mut a = x(zone.start as f64);
    let mut b = x(end as f64);
    if hit.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if (hit.dragged() || hit.clicked())
        && let Some(pos) = hit.interact_pointer_pos()
    {
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
        let right = *edge.get_or_insert_with(|| (origin.x - b).abs() < (origin.x - a).abs());
        let index =
            (((pos.x - r.left()) / r.width()).clamp(0., 1.) as f64 * n as f64).round() as usize;
        if right {
            end = index.clamp(zone.start + 1, n);
            zone.end = Some(end);
            b = x(end as f64);
        } else {
            zone.start = index.min(end - 1);
            a = x(zone.start as f64);
        }
    }
    if !hit.is_pointer_button_down_on() {
        *edge = None;
    }
    fill(
        p,
        box_at(a, r.top(), b - a, r.height()),
        0,
        mix(BG, MINT, 0.12),
    );
    let half = 0.46 * r.height();
    let mid = r.center().y;
    hline(p, r.left(), r.right(), mid, RULE);
    for i in 0..r.width().ceil() as usize {
        let t = sample.seconds() / r.width() as f64;
        let [lo, hi] = sample.peak_for(i as f64 * t, (i + 1) as f64 * t, zone.channels);
        let left = r.left() + i as f32;
        let top = mid - half * hi.clamp(-1., 1.);
        let bottom = mid - half * lo.clamp(-1., 1.);
        vline(
            p,
            left,
            top,
            bottom.max(top + 0.6),
            if left >= a && left < b { MINT } else { DIM },
        );
    }
    for (x, dir) in [(a, 1.), (b, -1.)] {
        vline(p, x, r.top(), r.bottom(), MINT);
        fill(
            p,
            box_at(x + if dir > 0. { 0. } else { -7. }, r.top(), 7., 11.),
            1,
            MINT,
        );
    }
    if let Some(sec) = cursor
        && let Some(at) = zone.reader(sample, 0.).playhead(sec)
    {
        vline(p, x(at), r.top(), r.bottom(), TEXT);
    }
}

fn settings(ui: &mut Ui, sample: &Sample, z: &mut SampleZone) {
    let n = sample.frames.len();
    let mut end = z.end_frame(sample);
    ui.horizontal(|ui| {
        ui.label("Start");
        ui.add_sized(
            [100., 28.],
            DragValue::new(&mut z.start).range(0..=end - 1).speed(1.),
        );
        ui.label("End");
        if ui
            .add_sized(
                [100., 28.],
                DragValue::new(&mut end).range(z.start + 1..=n).speed(1.),
            )
            .changed()
        {
            z.end = Some(end);
        }
        muted(ui, "frames");
        if ui.button("Full source").clicked() {
            z.start = 0;
            z.end = None;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.3} s", z.reader(sample, 0.).duration())).color(MINT),
            );
        });
    });
    ui.horizontal(|ui| {
        for (mode, label) in [
            (Playback::Gate, "Gate"),
            (Playback::OneShot, "One-shot"),
            (Playback::Loop, "Loop"),
        ] {
            ui.selectable_value(&mut z.mode, mode, label);
        }
        ui.checkbox(&mut z.reverse, "Reverse");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ComboBox::from_id_salt("sample channel")
                .width(97.)
                .selected_text(format!("{:?}", z.channels))
                .show_ui(ui, |ui| {
                    for side in [Channels::Stereo, Channels::Left, Channels::Right] {
                        ui.selectable_value(&mut z.channels, side, format!("{side:?}"));
                    }
                });
        });
    });
    ui.horizontal(|ui| {
        ui.add_sized(
            [123., 28.],
            DragValue::new(&mut z.tune)
                .prefix("Tune  ")
                .suffix(" st")
                .speed(0.1)
                .max_decimals(3)
                .range(-84.0..=84.),
        );
        ui.add_sized(
            [117., 28.],
            DragValue::new(&mut z.gain_db)
                .prefix("Gain  ")
                .suffix(" dB")
                .speed(0.1)
                .max_decimals(2)
                .range(-90.0..=24.),
        );
        ui.add_sized(
            [103., 28.],
            DragValue::new(&mut z.pan)
                .prefix("Pan  ")
                .speed(0.01)
                .max_decimals(2)
                .range(-1.0..=1.),
        );
        ui.add_enabled(
            z.mode == Playback::Loop,
            DragValue::new(&mut z.crossfade_ms)
                .prefix("Blend  ")
                .suffix(" ms")
                .speed(0.5)
                .max_decimals(2)
                .range(0.0..=500.),
        )
        .on_hover_text("Crossfade the loop boundary");
    });
}

impl Studio {
    pub(in crate::ui) fn instrument_from_clip(&mut self, clip: Id, kit: bool) {
        let label = if kit {
            "Slice to drum kit"
        } else {
            "Create sampler"
        };
        if let Some(track) = self.command(label, Edit::SampleClip { clip, kit }) {
            self.view.select_track(track);
            self.view.arrangement.scroll_to = track;
            if kit {
                let id = self.p().track(track).unwrap().clips[0].id;
                self.select(id);
                self.view.drums.roll = false;
                self.view.pane(Pane::Editor);
                self.notify("Eight pads created · Source clip muted · Right-click a pad to edit");
            } else {
                self.view.pane(Pane::Devices);
                self.notify("Sampler ready · Play the keys or edit the sample zone");
            }
        }
    }
    pub(in crate::ui) fn edit_zone(&mut self, track: Id, key: Option<u8>) {
        if self.locked() {
            self.notify("Stop recording before editing samples");
            return;
        }
        let Ok(t) = self.p().track(track) else {
            return;
        };
        let instrument = t.instrument.clone();
        self.dialog = Some(Dialog::Zone(Draft {
            track,
            key,
            instrument,
            drag_right: None,
        }));
    }
    pub(super) fn zone_dialog(&mut self, ui: &mut Ui, d: &mut Draft) -> bool {
        ui.set_width(534.);
        let kit = d.key.is_some();
        heading(ui, if kit { "Drum samples" } else { "Sample zone" });
        let before = (d.key, d.current());
        if let Some(key) = &mut d.key {
            ui.horizontal(|ui| {
                for (idx, (letter, note, title)) in drums::PAD.iter().enumerate() {
                    let text = format!("{}  {:02}", letter.name(), idx + 1);
                    let color = if d.instrument.pads.contains_key(note) {
                        MINT
                    } else {
                        SOFT
                    };
                    ui.selectable_value(key, *note, RichText::new(text).color(color))
                        .on_hover_text(format!("{title} · Note {note}"));
                }
            });
        }
        let mut asset = d.current().map(|p| p.asset);
        let mut load = false;
        let mut play = false;
        let cue = self.audio.client.audition();
        let playing = cue.is_some_and(|(id, _)| Some(id) == asset);
        ui.horizontal(|ui| {
            play = ui
                .add_enabled(
                    asset.is_some(),
                    Button::new(if playing { "Stop" } else { "Preview" }),
                )
                .clicked();
            let name = asset
                .and_then(|id| self.p().assets.get(&id))
                .map_or("Choose project audio", |s| &s.name);
            ComboBox::from_id_salt("sample source")
                .width(268.)
                .truncate()
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (&id, s) in &self.p().assets {
                        ui.selectable_value(
                            &mut asset,
                            Some(id),
                            format!("{}  ·  {:.2} s", s.name, s.seconds()),
                        );
                    }
                    if self.p().assets.is_empty() {
                        muted(ui, "No audio in this project yet");
                    }
                });
            load = ui.button("Load file…").clicked();
            if ui.button("Reset").clicked() {
                asset = None;
            }
        });
        if load {
            self.import_sample(d.track, d.key, d.instrument.clone());
            return true;
        }
        if asset != d.current().map(|p| p.asset) {
            d.set(asset.map(|asset| DrumPad {
                asset,
                zone: if kit {
                    SampleZone::one_shot()
                } else {
                    SampleZone::default()
                },
            }));
        }
        if let Some(mut pad) = d.current()
            && let Some(sample) = self.p().assets.get(&pad.asset)
        {
            waveform(
                ui,
                sample,
                &mut pad.zone,
                &mut d.drag_right,
                cue.filter(|(id, _)| *id == pad.asset).map(|p| p.1),
            );
            settings(ui, sample, &mut pad.zone);
            d.set(Some(pad));
            muted(
                ui,
                "Drag either edge to trim. Gate follows the key. One-shot plays to the end of the slice.",
            );
        } else {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 109.), Sense::hover());
            fill(ui.painter(), r, 5, BG);
            text(
                ui.painter(),
                r.center(),
                Align2::CENTER_CENTER,
                if kit {
                    "Synthesized drum  ·  Select a recording to replace it"
                } else {
                    "Select a source or load an audio file"
                },
                13.,
                SUB,
            );
            ui.add_space(116.);
            muted(
                ui,
                "Assign a sample from Project Media or load a WAV, AIFF, FLAC, MP3 or Ogg file.",
            );
        }
        if play && !playing {
            self.audio.resume();
            let result = self.audio.client.preview_zone(d.current());
            self.check(result);
        } else if play || (before != (d.key, d.current()) && cue.is_some()) {
            let _ = self.audio.client.preview_asset(None);
        }
        let mut done = false;
        if action(ui, if kit { "Apply pads" } else { "Apply zone" }, &mut done) {
            done = self
                .edit("Edit sample mapping", |p| {
                    p.track_mut(d.track)?.instrument = d.instrument.clone();
                    Ok(())
                })
                .is_some();
        }
        done
    }
}
