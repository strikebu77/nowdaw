use super::*;

pub(in crate::ui) struct Tools {
    clip: Id,
    revision: u64,
    key: Option<MusicalKey>,
    operation: Option<NoteTransform>,
}
pub(super) fn key_controls(ui: &mut Ui, guide: &mut Option<MusicalKey>) {
    let mut enabled = guide.is_some();
    let mut key = guide.unwrap_or_default();
    ui.horizontal(|ui| {
        ui.checkbox(&mut enabled, "Scale guide");
        ComboBox::from_id_salt("tonic")
            .width(63.)
            .selected_text(pitch_class(key.root))
            .show_ui(ui, |ui| {
                for n in 0..12 {
                    if ui
                        .selectable_value(&mut key.root, n, pitch_class(n))
                        .clicked()
                    {
                        enabled = true;
                    }
                }
            });
        ComboBox::from_id_salt("scale")
            .width(163.)
            .selected_text(key.scale.label())
            .show_ui(ui, |ui| {
                for scale in Scale::ALL {
                    if ui
                        .selectable_value(&mut key.scale, scale, scale.label())
                        .clicked()
                    {
                        enabled = true;
                    }
                }
            });
    });
    ui.add_enabled(
        enabled,
        egui::Checkbox::new(&mut key.snap, "Snap new piano roll notes to this scale"),
    );
    *guide = enabled.then_some(key);
}

fn name(op: Option<NoteTransform>) -> &'static str {
    match op {
        None => "Keep original notes",
        Some(NoteTransform::Transpose { .. }) => "Transpose",
        Some(NoteTransform::Scale { .. }) => "Fit to scale",
        Some(NoteTransform::Legato) => "Legato",
        Some(NoteTransform::Reverse) => "Reverse",
        Some(NoteTransform::Velocity { .. }) => "Adjust velocity",
        Some(NoteTransform::Humanize { .. }) => "Humanize",
    }
}

impl Studio {
    pub(in crate::ui) fn midi_tools(&mut self) {
        if self.locked() {
            self.notify("Stop recording before editing notes");
            return;
        }
        let Some(c) = self.selected().filter(|c| c.is_midi()) else {
            self.notify("Select a MIDI clip first");
            return;
        };
        self.dialog = Some(Dialog::MidiTools(Tools {
            clip: c.id,
            revision: self.session.revision(),
            key: self.p().key,
            operation: None,
        }));
    }
    pub(super) fn note_dialog(&mut self, ui: &mut Ui, tools: &mut Tools) -> bool {
        if tools.revision != self.session.revision() {
            self.notify("Project changed. Reopen MIDI tools to edit the new notes.");
            return true;
        }
        let Ok(c) = self.p().clip(tools.clip) else {
            return true;
        };
        heading(ui, "MIDI tools");
        key_controls(ui, &mut tools.key);
        if let Some(key) = tools.key {
            let names = key
                .scale
                .intervals()
                .iter()
                .map(|n| pitch_class(key.root + n))
                .collect::<Vec<_>>()
                .join("    ");
            ui.label(RichText::new(names).color(MINT).strong());
        } else {
            muted(
                ui,
                "The scale guide highlights rows across instrument clips.",
            );
        }
        ui.separator();
        let indices = (!self.view.notes.is_empty())
            .then(|| self.view.notes.iter().copied().collect::<Vec<_>>());
        let visible = c
            .notes()
            .iter()
            .filter(|n| n.end() > c.offset() && n.beat < c.offset() + c.length)
            .count();
        let count = indices.as_ref().map_or(visible, Vec::len);
        let scope = if indices.is_some() {
            "selected"
        } else {
            "visible"
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "{count} {scope} note{}",
                    if count == 1 { "" } else { "s" }
                ))
                .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(&c.name).color(SUB)).truncate());
            });
        });
        let options = [
            None,
            Some(NoteTransform::Transpose { semitones: 12 }),
            Some(NoteTransform::Scale { degrees: 0 }),
            Some(NoteTransform::Legato),
            Some(NoteTransform::Reverse),
            Some(NoteTransform::Velocity {
                percent: 100,
                offset: 8,
            }),
            Some(NoteTransform::Humanize {
                timing_ms: 10.,
                velocity: 6,
                seed: 1,
            }),
        ];
        ui.add_enabled_ui(count > 0, |ui| {
            ComboBox::from_id_salt("note tools")
                .height(290.)
                .width(ui.available_width())
                .selected_text(name(tools.operation))
                .show_ui(ui, |ui| {
                    for option in options {
                        if ui
                            .selectable_label(name(tools.operation) == name(option), name(option))
                            .clicked()
                        {
                            tools.operation = option;
                            if matches!(option, Some(NoteTransform::Scale { .. }))
                                && tools.key.is_none()
                            {
                                tools.key = Some(MusicalKey::default());
                            }
                        }
                    }
                });
        });
        ui.spacing_mut().slider_width = 170.;
        match &mut tools.operation {
            None => muted(
                ui,
                "Change the project guide here or choose a note edit above.",
            ),
            Some(NoteTransform::Transpose { semitones }) => {
                ui.add(Slider::new(semitones, -48..=48).text("Semitones"));
                muted(
                    ui,
                    "Moves the notes together. Clip transposition stays unchanged.",
                );
            }
            Some(NoteTransform::Scale { degrees }) => {
                ui.add(Slider::new(degrees, -14..=14).text("Scale steps"));
                muted(
                    ui,
                    "Zero fits each note to the nearest scale tone. Other values shift it by scale steps after fitting.",
                );
            }
            Some(NoteTransform::Legato) => muted(
                ui,
                "Extend or shorten each note to the next onset. Chord tones stay together. The final notes reach the clip end.",
            ),
            Some(NoteTransform::Reverse) => muted(
                ui,
                if indices.is_some() {
                    "Mirror notes within the selected time span."
                } else {
                    "Mirror the visible performance across the clip."
                },
            ),
            Some(NoteTransform::Velocity { percent, offset }) => {
                ui.add(Slider::new(percent, 0..=200).suffix("%").text("Scale"));
                ui.add(Slider::new(offset, -127..=127).text("Add"));
                muted(ui, "Set Scale to 0% and Add to the desired fixed velocity.");
            }
            Some(NoteTransform::Humanize {
                timing_ms,
                velocity,
                seed,
            }) => {
                ui.add(
                    Slider::new(timing_ms, 0.0..=100.)
                        .max_decimals(1)
                        .text("Timing ± ms"),
                );
                ui.add(Slider::new(velocity, 0..=64).text("Velocity ±"));
                ui.horizontal(|ui| {
                    ui.add(DragValue::new(seed).prefix("Seed  "));
                    if ui.button("New variation").clicked() {
                        *seed = seed.wrapping_add(1);
                    }
                });
                muted(
                    ui,
                    "Chord notes move together. Reuse a seed for the same variation.",
                );
            }
        }
        let mut done = false;
        if action(ui, "Apply", &mut done) {
            let operation = tools.operation;
            let clip = tools.clip;
            if tools.key == self.p().key && operation.is_none() {
                return true;
            }
            let label = if operation.is_none() {
                "Scale guide"
            } else {
                name(operation)
            };
            if self
                .edit(label, |p| {
                    p.key = tools.key;
                    if let Some(transform) = operation {
                        Edit::TransformNotes {
                            clip,
                            indices,
                            transform,
                        }
                        .apply(p)?;
                    }
                    Ok(())
                })
                .is_some()
            {
                if matches!(
                    operation,
                    Some(NoteTransform::Transpose { .. } | NoteTransform::Scale { .. })
                ) {
                    self.view.editor.fit(self.session.project().clip(clip).ok());
                }
                self.notify(if operation.is_some() {
                    format!("{label} · {count} notes")
                } else {
                    "Scale guide updated".into()
                });
                done = true;
            }
        }
        done
    }
}
