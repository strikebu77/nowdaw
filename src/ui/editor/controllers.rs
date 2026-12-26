use super::*;
impl Studio {
    pub(super) fn controller_menu(&mut self, ui: &mut Ui, c: &Clip, r: Rect) {
        let lane = self.view.editor.lane;
        let response = hit(
            ui,
            r,
            ("controller_menu", c.id),
            "Choose velocity, pitch bend, modulation or expression",
        );
        let p = ui.painter();
        fill(p, r, 0, if response.hovered() { HOVER } else { BAR });
        let title = match lane {
            Some(Controller::PitchBend) => "Bend",
            Some(Controller::Modulation) => "Mod",
            Some(Controller::Expression) => "Expr",
            None => "Vel",
        };
        let color = if lane.is_some() { MINT } else { SOFT };
        strong(
            p,
            r.center() - vec2(0., 6.),
            Align2::CENTER_CENTER,
            title,
            11.,
            color,
        );
        icon(p, r.center() + vec2(0., 9.), ic::CARET_DOWN, 12., color);
        popup(&response, 212., |ui| {
            for option in std::iter::once(None).chain(Controller::ALL.map(Some)) {
                let name = option.map_or("Velocity", Controller::label);
                let key = match option {
                    Some(Controller::PitchBend) => "14-bit",
                    Some(Controller::Modulation) => "CC 1",
                    Some(Controller::Expression) => "CC 11",
                    None => "",
                };
                let glyph = if lane == option {
                    ic::CHECK
                } else {
                    ic::EQUALIZER
                };
                if menu(ui, glyph, name, key) {
                    self.view.editor.lane = option;
                    self.view.editor.stroke = None;
                }
            }
            if let Some(controller) = lane {
                ui.separator();
                if menu(ui, ic::TRASH, "Clear this lane", "") {
                    let events = c
                        .controllers()
                        .iter()
                        .copied()
                        .filter(|e| e.controller != controller)
                        .collect();
                    self.command(
                        "Clear MIDI lane",
                        Edit::MidiControllers { clip: c.id, events },
                    );
                }
            }
        });
    }

    pub(super) fn controller_lane(
        &mut self,
        ui: &mut Ui,
        c: &Clip,
        g: Roll,
        r: Rect,
        controller: Controller,
    ) {
        let response = ui
            .interact(
                r,
                ui.id().with(("controllers", c.id)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::Crosshair);
        let p = ui.painter().with_clip_rect(r);
        let color = self.color();
        let area = r.shrink2(vec2(0., 6.));
        let range = controller.range();
        let min = *range.start() as f32;
        let max = *range.end() as f32;
        let y = |v: i16| area.bottom() - area.height() * (v as f32 - min) / (max - min);
        let first = g.start + g.offset;
        let last = g.time(area.right()) + g.offset;
        let events = c.controllers();
        let start = events.partition_point(|e| e.beat < first);
        let stop = events.partition_point(|e| e.beat <= last);
        let initial = controller.initial();
        let base = if controller == Controller::PitchBend {
            y(0)
        } else {
            area.bottom()
        };
        hline(&p, area.left(), area.right(), base, RULE);
        let mut last_y = y(events[..start]
            .iter()
            .rev()
            .find(|e| e.controller == controller)
            .map_or(initial, |e| e.value));
        let mut last_x = area.left();
        let section = |from: f32, to: f32, level: f32| {
            if to <= from {
                return;
            }
            fill(
                &p,
                Rect::from_two_pos(pos2(from, base), pos2(to, level)),
                0,
                color.gamma_multiply(0.18),
            );
            hline(&p, from, to, level, color);
        };
        let mut column = f32::NEG_INFINITY;
        for event in events[start..stop]
            .iter()
            .filter(|e| e.controller == controller)
        {
            let x = g.x(event.beat);
            let level = y(event.value);
            if x.floor() > column {
                section(last_x, x, last_y);
                vline(&p, x, last_y.min(level), last_y.max(level), color);
                p.circle_filled(pos2(x, level), 2.6, color);
                column = x.floor();
                last_x = x;
            }
            last_y = level;
        }
        section(last_x, area.right(), last_y);

        let mods = ui.input(|i| i.modifiers);
        let grid = (self.view.snap && !mods.alt).then_some(self.view.grid);
        let point = |pos: Pos2| {
            let time = g.time(pos.x);
            let beat = grid
                .map_or(time, |s| (time / s).round() * s)
                .clamp(0., (c.length - MIN_BEAT).max(0.));
            let frac = ((area.bottom() - pos.y) / area.height()).clamp(0., 1.);
            let value = if mods.shift
                || (controller == Controller::PitchBend && (pos.y - y(0)).abs() <= 1.5)
            {
                initial
            } else {
                (min + frac * (max - min)).round() as i16
            };
            ControlChange {
                beat: g.offset + beat,
                controller,
                value,
            }
        };
        let Some(pos) = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos())
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
        else {
            return;
        };
        let to = point(pos);
        if response.hovered() || response.dragged() {
            let x = g.x(to.beat);
            let level = y(to.value);
            vline(&p, x, area.top(), area.bottom(), SOFT);
            p.circle_filled(pos2(x, level), 3.7, TEXT);
            self.hint = format!(
                "{}   {}    ·    Drag to draw   ·   Shift to reset   ·   Alt for free timing   ·   Right-click to remove",
                controller.label(),
                to.value
            );
        }
        if response.secondary_clicked() {
            if let Some((index, _)) = events
                .iter()
                .enumerate()
                .filter(|(_, e)| e.controller == controller && (g.x(e.beat) - pos.x).abs() <= 8.)
                .min_by(|(_, a), (_, b)| {
                    (g.x(a.beat) - pos.x)
                        .abs()
                        .total_cmp(&(g.x(b.beat) - pos.x).abs())
                })
            {
                let mut next = events.to_vec();
                next.remove(index);
                self.command(
                    "Remove controller event",
                    Edit::MidiControllers {
                        clip: c.id,
                        events: next,
                    },
                );
            }
            return;
        }
        if response.drag_started() || response.clicked() {
            let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            self.view.editor.stroke = Some(point(start));
        }
        if (response.dragged() || response.clicked() || response.drag_stopped())
            && let Some(from) = self.view.editor.stroke
        {
            let a = from.beat.min(to.beat);
            let b = from.beat.max(to.beat);
            let mut next = events
                .iter()
                .copied()
                .filter(|e| e.controller != controller || e.beat < a - 1e-9 || e.beat > b + 1e-9)
                .collect::<Vec<_>>();
            let step = grid.unwrap_or(3. / g.ppb as f64);
            let count = if grid.is_some() {
                ((b - a) / step).round()
            } else {
                ((b - a) / step).ceil()
            }
            .min(1024.) as usize;
            for i in 0..count {
                let f = i as f64 / count as f64;
                let value = (from.value as f64 + (to.value - from.value) as f64 * f).round() as i16;
                next.push(ControlChange {
                    beat: from.beat + (to.beat - from.beat) * f,
                    value,
                    controller,
                });
            }
            next.push(to);
            self.drag("Draw MIDI controls", |p| {
                p.clip_mut(c.id)?.set_controllers(next)
            });
            self.view.editor.stroke = Some(to);
        }
        if response.drag_stopped() || response.clicked() {
            self.view.editor.stroke = None;
        }
    }
}
