use super::*;

pub(in crate::ui) struct Draft {
    initial: f64,
    changes: Vec<TempoPoint>,
    cursor: f64,
    message: Option<String>,
}
impl Studio {
    pub(in crate::ui) fn tempo_map(&mut self) {
        if self.locked() {
            self.notify("Stop recording before changing tempo");
            return;
        }
        let p = self.p();
        let cursor = self.snap_song(self.beat());
        self.dialog = Some(Dialog::Tempo(Draft {
            initial: p.bpm,
            changes: p.tempo_changes.points().collect(),
            cursor: if cursor > 0. {
                cursor
            } else {
                p.bars().beat(2.)
            },
            message: None,
        }));
    }

    pub(super) fn tempo_dialog(&mut self, ui: &mut Ui, d: &mut Draft) -> bool {
        let mut done = false;
        ui.set_width(460.);
        heading(ui, "Tempo map");
        muted(
            ui,
            "Click the graph to add a tempo change, or enter its beat and BPM below.",
        );
        let bars = self.p().bars();
        let bar = bars.at(d.cursor).meter.bar();
        let last = d
            .changes
            .iter()
            .map(|p| p.beat + bar)
            .fold(d.cursor + bar, f64::max);
        let end = bars.beat(bars.number(self.p().end().max(last)).ceil().max(5.));
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 94.), Sense::click());
        let p = ui.painter().clone();
        fill(&p, r, 6, PANEL);
        let plot = r.shrink2(vec2(12., 10.));
        let x = |beat: f64| plot.left() + plot.width() * (beat / end) as f32;
        let min = d.changes.iter().map(|p| p.bpm).fold(d.initial, f64::min);
        let max = d.changes.iter().map(|p| p.bpm).fold(d.initial, f64::max);
        let low = (min - 25.).max(20.);
        let high = (max + 25.).min(400.);
        let y = |bpm: f64| plot.bottom() - plot.height() * ((bpm - low) / (high - low)) as f32;
        guides::lines(
            bars,
            0.,
            end,
            plot.width() / end as f32,
            23.,
            false,
            |line| {
                if line.pulse == 1 {
                    vline(&p, x(line.beat), plot.top(), plot.bottom(), LINE);
                }
            },
        );
        let mut previous = 0.;
        let mut bpm = d.initial;
        for point in &d.changes {
            let at = x(point.beat);
            hline(&p, x(previous), at, y(bpm), MINT);
            vline(
                &p,
                at,
                y(bpm).min(y(point.bpm)),
                y(bpm).max(y(point.bpm)),
                MINT,
            );
            p.circle_filled(pos2(at, y(point.bpm)), 3.7, MINT);
            previous = point.beat;
            bpm = point.bpm;
        }
        hline(&p, x(previous), plot.right(), y(bpm), MINT);
        vline(&p, x(d.cursor), plot.top(), plot.bottom(), AMBER);
        if response.hovered()
            && let Some(pos) = response.hover_pos()
        {
            let at = self
                .snap_song((pos.x - plot.left()) as f64 * end / plot.width() as f64)
                .clamp(0., MAX_BEAT);
            let value = (low
                + (plot.bottom() - pos.y) as f64 * (high - low) / plot.height() as f64)
                .round()
                .clamp(20., 400.);
            let (bar, pulse, tick) = bars.position(at);
            p.circle_stroke(pos2(x(at), y(value)), 5., Stroke::new(1.5, TEXT));
            response.clone().on_hover_text(format!(
                "{bar:02}.{pulse:02}.{tick:03}   ·   {value:.0} BPM"
            ));
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let beat = (pos.x - plot.left()) as f64 * end / plot.width() as f64;
            let beat = self.snap_song(beat).clamp(0., MAX_BEAT);
            let value = (low
                + (plot.bottom() - pos.y) as f64 * (high - low) / plot.height() as f64)
                .round()
                .clamp(20., 400.);
            if beat == 0. {
                d.initial = value;
            } else if let Some(point) = d
                .changes
                .iter_mut()
                .find(|t| (t.beat - beat).abs() < MIN_BEAT)
            {
                point.bpm = value;
            } else {
                d.changes.push(TempoPoint { beat, bpm: value });
                d.changes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            }
        }
        ui.horizontal(|ui| {
            ui.label("Initial tempo");
            ui.add(
                DragValue::new(&mut d.initial)
                    .range(20.0..=400.)
                    .speed(0.25)
                    .suffix(" BPM")
                    .max_decimals(3),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Add change").clicked() {
                    let mut beat = d.cursor;
                    while beat < MAX_BEAT
                        && d.changes.iter().any(|p| (p.beat - beat).abs() < MIN_BEAT)
                    {
                        beat += bar;
                    }
                    let bpm = d
                        .changes
                        .iter()
                        .rev()
                        .find(|p| p.beat < beat)
                        .map_or(d.initial, |p| p.bpm);
                    if beat <= MAX_BEAT && !d.changes.iter().any(|p| p.beat == beat) {
                        d.changes.push(TempoPoint { beat, bpm });
                        d.changes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                    }
                }
                ui.add(
                    DragValue::new(&mut d.cursor)
                        .range(MIN_BEAT..=MAX_BEAT)
                        .speed(0.125)
                        .max_decimals(4)
                        .prefix("Beat "),
                );
            });
        });
        ui.separator();
        let mut remove = None;
        ScrollArea::vertical()
            .id_salt("tempo events")
            .max_height(136.)
            .auto_shrink([false, false])
            .show_rows(ui, 30., d.changes.len().max(1), |ui, range| {
                if d.changes.is_empty() {
                    muted(ui, "One tempo throughout the project.");
                    return;
                }
                for index in range {
                    let point = &mut d.changes[index];
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            let (bar, pulse, tick) = bars.position(point.beat);
                            ui.add_sized(
                                [98., 23.],
                                Label::new(
                                    RichText::new(format!("{bar:02}.{pulse:02}.{tick:03}"))
                                        .monospace()
                                        .color(MINT),
                                ),
                            );
                            ui.label("Beat");
                            ui.add(
                                DragValue::new(&mut point.beat)
                                    .speed(0.125)
                                    .range(MIN_BEAT..=MAX_BEAT)
                                    .max_decimals(5),
                            );
                            ui.add_space(12.);
                            ui.add(
                                DragValue::new(&mut point.bpm)
                                    .speed(0.25)
                                    .range(20.0..=400.)
                                    .suffix(" BPM")
                                    .max_decimals(3),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Remove").clicked() {
                                    remove = Some(index);
                                }
                            });
                        })
                    });
                }
            });
        if let Some(i) = remove {
            d.changes.remove(i);
        }
        if let Some(message) = &d.message {
            ui.colored_label(AMBER, message);
        } else {
            muted(
                ui,
                "MIDI follows each tempo. Recorded audio keeps its playback speed.",
            );
        }
        if action(ui, "Apply tempo map", &mut done) {
            d.changes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let result = self.session.edit("Edit tempo map", |p| {
                p.set_tempo(d.initial, d.changes.clone().try_into()?)
            });
            match result {
                Ok(()) => done = true,
                Err(e) => d.message = Some(e.to_string()),
            }
        }
        done
    }
}
