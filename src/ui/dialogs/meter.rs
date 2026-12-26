use super::*;

pub(in crate::ui) struct Draft {
    initial: Meter,
    changes: Vec<MeterPoint>,
    cursor: f64,
    next: Meter,
}

fn signature(ui: &mut Ui, m: &mut Meter) {
    ui.add(DragValue::new(&mut m.beats).range(1..=32));
    ui.label("/");
    ComboBox::from_id_salt("denominator")
        .width(55.)
        .selected_text(m.unit.to_string())
        .show_ui(ui, |ui| {
            for n in [1, 2, 4, 8, 16, 32] {
                ui.selectable_value(&mut m.unit, n, n.to_string());
            }
        });
}

impl Studio {
    pub(in crate::ui) fn meter_map(&mut self) {
        if self.locked() {
            self.notify("Stop recording before changing time signatures");
            return;
        }
        let p = self.p();
        let cursor = self.snap_song(self.beat());
        self.dialog = Some(Dialog::Meter(Draft {
            initial: p.meter,
            changes: p.meter_changes.points().collect(),
            cursor: if cursor > 0. {
                cursor
            } else {
                p.bars().beat(5.)
            },
            next: Meter { beats: 3, unit: 4 },
        }));
    }

    pub(super) fn meter_dialog(&mut self, ui: &mut Ui, d: &mut Draft) -> bool {
        ui.set_width(472.);
        heading(ui, "Time signatures");
        muted(
            ui,
            "Click a bar in the preview or enter a beat to start a new measure.",
        );
        ui.add_space(4.);
        d.changes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let map = MeterMap::try_from(d.changes.clone());
        let bars = map
            .as_ref()
            .unwrap_or(&self.p().meter_changes)
            .bars(d.initial);
        let last = d.changes.last().map_or(d.cursor, |p| p.beat.max(d.cursor));
        let end = self
            .p()
            .end()
            .max(bars.beat((bars.number(last).ceil() + 4.).max(9.)));
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 74.), Sense::click());
        let p = ui.painter().clone();
        fill(&p, r, 5, BG);
        let plot = r.shrink2(vec2(10., 7.));
        let scale = plot.width() / end as f32;
        let x = |beat: f64| plot.left() + scale * beat as f32;
        for (i, s) in bars.sections(0., end).enumerate() {
            let width = x(s.end.min(end)) - x(s.start);
            let col = if i % 2 == 0 { MINT } else { rgb(0xada0ff) };
            let area = box_at(x(s.start), plot.top(), width, 36.);
            fill(&p, area, 0, mix(BG, col, 0.15));
            fill(
                &p,
                box_at(area.left(), area.top(), area.width(), 2.),
                0,
                col,
            );
            if width > 33. {
                label_fit(
                    &p,
                    area.shrink2(vec2(7., 0.)),
                    &format!("{}/{}", s.meter.beats, s.meter.unit),
                    13.,
                    col,
                    true,
                );
            }
        }
        guides::lines(bars, 0., end, scale, 26., false, |line| {
            if line.pulse != 1 {
                return;
            }
            let x = x(line.beat);
            vline(&p, x, plot.top() + 28., plot.top() + 42., SUB);
            if line.room > 18. {
                mono(
                    &p,
                    pos2(x + 4., plot.bottom() - 8.),
                    Align2::LEFT_CENTER,
                    line.bar,
                    10.5,
                    SOFT,
                );
            }
        });
        let at = |pos: Pos2| {
            bars.snap(((pos.x - plot.left()) / scale) as f64)
                .clamp(0., MAX_BEAT)
        };
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            d.cursor = at(pos).max(bars.beat(2.));
        }
        if let Some(pos) = response.hover_pos() {
            let beat = at(pos);
            vline(&p, x(beat), plot.top(), plot.bottom(), TEXT);
            response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "Bar {}   ·   Beat {beat:.3}",
                    bars.position(beat).0
                ));
        }
        vline(&p, x(d.cursor), plot.top(), plot.bottom(), AMBER);
        p.circle_filled(pos2(x(d.cursor), plot.top() + 2.), 3., AMBER);
        ui.add_space(3.);
        ui.horizontal(|ui| {
            ui.add_sized([98., 23.], Label::new("Starting meter"));
            signature(ui, &mut d.initial);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                muted(ui, "Beat 0  ·  Bar 1");
            });
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_sized(
                [98., 24.],
                DragValue::new(&mut d.cursor)
                    .prefix("Beat ")
                    .speed(0.125)
                    .range(MIN_BEAT..=MAX_BEAT)
                    .max_decimals(4),
            );
            signature(ui, &mut d.next);
            let current = d
                .changes
                .iter()
                .position(|p| (p.beat - d.cursor).abs() < MIN_BEAT);
            let (bar, pulse, _) = bars.position(d.cursor);
            muted(ui, &format!("Bar {bar}.{pulse}"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(if current.is_some() {
                        "Replace"
                    } else {
                        "+ Add change"
                    })
                    .clicked()
                {
                    let change = MeterPoint {
                        beat: d.cursor,
                        meter: d.next,
                    };
                    if let Some(i) = current {
                        d.changes[i] = change;
                    } else {
                        d.changes.push(change);
                    }
                    d.cursor = (d.cursor + d.next.bar() * 4.).min(MAX_BEAT);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.add_sized(
                [98., 22.],
                Label::new(RichText::new("Quick picks").color(SUB).size(12.)),
            );
            for (beats, unit) in [(3, 4), (4, 4), (5, 4), (6, 8), (7, 8), (12, 8)] {
                ui.selectable_value(
                    &mut d.next,
                    Meter { beats, unit },
                    format!("{beats}/{unit}"),
                );
            }
        });
        ui.separator();
        let mut remove = None;
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 4.;
        ScrollArea::vertical()
            .id_salt("signature events")
            .max_height(103.)
            .auto_shrink([false, false])
            .show_rows(ui, 30., d.changes.len().max(1), |ui, range| {
                if d.changes.is_empty() {
                    muted(ui, "The starting meter applies to the whole project.");
                    return;
                }
                for i in range {
                    let change = &mut d.changes[i];
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [98., 24.],
                                DragValue::new(&mut change.beat)
                                    .prefix("Beat ")
                                    .speed(0.125)
                                    .range(MIN_BEAT..=MAX_BEAT)
                                    .max_decimals(5),
                            );
                            signature(ui, &mut change.meter);
                            ui.colored_label(MINT, format!("Bar {}", bars.position(change.beat).0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                        });
                    });
                }
            });
        ui.spacing_mut().item_spacing.y = spacing;
        if let Some(i) = remove {
            d.changes.remove(i);
        }
        let mut done = false;
        let valid = match map {
            Ok(_) => {
                muted(
                    ui,
                    "A mid-bar change shortens the preceding measure. Clips stay in place.",
                );
                true
            }
            Err(e) => {
                ui.colored_label(AMBER, e.to_string());
                false
            }
        };
        if action(ui, "Apply signatures", &mut done) && valid {
            d.changes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let edit = Edit::MeterMap {
                meter: d.initial,
                changes: d.changes.clone(),
            };
            done = self.edit("Time signatures", |p| edit.apply(p)).is_some();
        }
        done
    }
}
