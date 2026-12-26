//! Audition and promote complete passes or snapped sections. The highlighted
//! bars are derived from normal arrangement clips, so undo, trim and split
//! appear here without maintaining another copy of the active performance.
use super::*;

impl Studio {
    pub(super) fn take_lanes(&mut self, ui: &mut Ui, r: Rect) {
        let track = self.view.track;
        let Ok(t) = self.p().track(track) else {
            return;
        };
        let sets = t.takes.clone();
        let Some(latest) = sets.last() else {
            return;
        };
        let active = self
            .view
            .take_set
            .and_then(|id| sets.iter().position(|g| g.id == id))
            .or_else(|| {
                self.selected()?
                    .take
                    .and_then(|id| sets.iter().position(|g| g.contains(id)))
            })
            .unwrap_or(sets.len() - 1);
        let set = sets.get(active).unwrap_or(latest);
        let joins: Vec<_> = t
            .clips
            .iter()
            .filter(|c| !c.is_midi() && !c.muted && c.take.is_some_and(|id| set.contains(id)))
            .map(|c| c.id)
            .collect();
        let range = set.range();
        let color = CATALOG[t.color];
        let painter = ui.painter().clone();
        fill(&painter, r, 0, BG);
        let y = r.top() + 21.;
        let left = r.left() + 15.;
        let change = button(
            ui,
            box_at(left, y - 14., 146., 28.),
            ic::STACK,
            &format!("Recording  {:02}    ", active + 1),
            false,
            "Select a loop recording",
        );
        icon(&painter, pos2(left + 130., y), ic::CARET_DOWN, 12., SUB);
        popup(&change, 208., |ui| {
            ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                for (i, s) in sets.iter().enumerate() {
                    if menu(
                        ui,
                        if i == active { ic::CHECK } else { ic::STACK },
                        &format!("Recording {:02}", i + 1),
                        &format!("{} takes", s.passes.len()),
                    ) {
                        self.view.take_set = Some(s.id);
                    }
                }
            });
        });
        let play = button(
            ui,
            box_at(r.right() - 284., y - 14., 130., 28.),
            ic::REPEAT,
            "Loop comp",
            false,
            "Set the loop to this recording and play it",
        );
        let keep = button(
            ui,
            box_at(r.right() - 145., y - 14., 130., 28.),
            ic::CHECK,
            "Keep comp",
            false,
            "Keep the chosen clips and release these alternate passes · Undo to restore",
        );
        if joins.len() > 1
            && button(
                ui,
                box_at(r.right() - 422., y - 14., 128., 28.),
                ic::WAVE_SINE,
                "Blend cuts",
                false,
                "Crossfade the cuts in this performance",
            )
            .clicked()
        {
            self.join_dialog(joins.clone());
        }
        label_fit(
            &painter,
            box_at(
                left + 164.,
                y - 12.,
                r.width() - if joins.len() > 1 { 625. } else { 487. },
                24.,
            ),
            "Click a pass to use it   ·   Drag across a pass to choose a section",
            12.,
            SOFT,
            false,
        );
        if play.clicked() && !self.locked() {
            if self.p().cycle != range {
                self.edit("Loop comp", |p| {
                    p.cycle = range;
                    Ok(())
                });
            }
            self.flags.cycle = true;
            self.audio.resume();
            let result = self.audio.client.transport(range.start, true, None);
            self.check(result);
        }
        if keep.clicked() {
            if self
                .edit("Keep comp", |p| p.keep_comp(track, set.id))
                .is_some()
            {
                self.view.pane(Pane::Editor);
                self.view.take_set = None;
                self.notify("Alternate passes released · Undo to restore them");
            }
            return;
        }

        let Some(t) = self.p().track(track).ok() else {
            return;
        };
        let x = left + 150.;
        let end = r.right() - 25.;
        let scale = (end - x) / range.len() as f32;
        let px = |beat: f64| x + ((beat - range.start) as f32) * scale;
        let snap = |x: f32, c: &Clip| {
            self.snap_song(range.start + (x - left - 150.) as f64 / scale as f64)
                .clamp(c.beat, c.end())
        };
        let title = box_at(x, r.top() + 45., end - x, 23.);
        fill(&painter, title, 4, PANEL);
        let comp: Vec<_> = t
            .clips
            .iter()
            .filter(|c| c.take.is_some_and(|id| set.contains(id)))
            .collect();
        strong(
            &painter,
            pos2(left + 10., title.center().y),
            Align2::LEFT_CENTER,
            "Comp",
            12.5,
            MINT,
        );
        for clip in &comp {
            let lane = set
                .passes
                .iter()
                .position(|t| Some(t.id) == clip.take)
                .unwrap();
            let r = box_at(
                px(clip.beat).max(x),
                title.top(),
                px(clip.end()).min(end) - px(clip.beat).max(x),
                title.height(),
            );
            if r.is_positive() {
                fill(&painter, r, 4, mix(BAR, color, 0.43));
                border(&painter, r, 4, color);
                if r.width() > 62. {
                    label_fit(
                        &painter,
                        r.shrink2(vec2(8., 0.)),
                        &set.passes[lane].name,
                        11.5,
                        TEXT,
                        true,
                    );
                }
            }
        }
        let title_response = hit(
            ui,
            title,
            ("comp position", set.id),
            "Seek within this recording",
        );
        let seek = title_response
            .clicked()
            .then(|| title_response.interact_pointer_pos())
            .flatten()
            .map(|pos| {
                self.snap_song(range.start + (pos.x - x) as f64 / scale as f64)
                    .clamp(range.start, range.end)
            });
        let body = box_at(
            left,
            title.bottom() + 6.,
            r.width() - 30.,
            r.bottom() - title.bottom() - 11.,
        );
        if !body.is_positive() {
            return;
        }
        let mut promote = None;
        let mut drag = self.view.take_drag;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            ScrollArea::vertical()
                .id_salt(("take lanes", set.id))
                .auto_shrink([false, false])
                .show_rows(ui, 52., set.passes.len(), |ui, rows| {
                    for index in rows {
                        let pass = &set.passes[index];
                        let (row, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 52.),
                            Sense::click_and_drag(),
                        );
                        let p = ui.painter();
                        let rr = box_at(
                            px(pass.beat),
                            row.top() + 2.,
                            (pass.length as f32 * scale).max(1.),
                            row.height() - 4.,
                        );
                        let used = comp.iter().any(|c| c.take == Some(pass.id));
                        let hover = response.hovered() || response.dragged();
                        fill(
                            p,
                            box_at(left, rr.top(), 141., rr.height()),
                            5,
                            if hover { HOVER } else { PANEL },
                        );
                        icon(
                            p,
                            pos2(left + 18., row.center().y),
                            if used { ic::CHECK_CIRCLE } else { ic::CIRCLE },
                            18.,
                            if used { MINT } else { SUB },
                        );
                        label_fit(
                            p,
                            box_at(left + 36., row.center().y - 19., 99., 21.),
                            &pass.name,
                            12.,
                            TEXT,
                            true,
                        );
                        let duration = self.p().timeline().duration(pass.beat, pass.end());
                        text(
                            p,
                            pos2(left + 36., row.center().y + 10.),
                            Align2::LEFT_CENTER,
                            format!("{duration:.2} s"),
                            11.,
                            SUB,
                        );
                        arrange::render_clip(p, rr, self.p(), pass, color, false, hover);
                        for c in comp.iter().filter(|c| c.take == Some(pass.id)) {
                            let a = px(c.beat).max(x);
                            let b = px(c.end()).min(end);
                            if b > a {
                                let section = box_at(a, rr.top(), b - a, rr.height());
                                border(p, section, 4, MINT);
                                fill(p, box_at(a, rr.bottom() - 3., b - a, 3.), 1, MINT);
                            }
                        }
                        if response.drag_started() {
                            drag = ui
                                .input(|i| i.pointer.press_origin())
                                .map(|pos| (pass.id, pos.x));
                        }
                        if response.clicked() {
                            promote = Some((pass.id, None));
                        } else if (response.dragged() || response.drag_stopped())
                            && let Some(pos) = response
                                .interact_pointer_pos()
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                            && let Some((id, origin)) = drag
                            && id == pass.id
                        {
                            let a = snap(origin.min(pos.x), pass);
                            let b = snap(origin.max(pos.x), pass);
                            if b - a >= MIN_BEAT {
                                let piece = box_at(px(a), rr.top(), px(b) - px(a), rr.height());
                                fill(p, piece, 3, tint(MINT, 68));
                                border(p, piece, 3, MINT);
                                if response.drag_stopped() {
                                    promote = Some((pass.id, Some(Region { start: a, end: b })));
                                }
                            }
                        }
                    }
                });
        });
        if (range.start..=range.end).contains(&self.beat()) {
            vline(&painter, px(self.beat()), title.top(), body.bottom(), TEXT);
        }
        self.view.take_drag = drag.filter(|_| ui.input(|i| i.pointer.primary_down()));
        if let Some(at) = seek {
            self.seek(at);
        }
        if let Some((take, range)) = promote
            && let Some(id) = self.command("Choose take", Edit::PromoteTake { track, take, range })
        {
            self.select(id);
            self.view.take_set = Some(set.id);
        }
    }
}
