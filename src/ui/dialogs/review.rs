//! Local A/B comparison for an agent's optional proposed edit. Playback can
//! borrow the draft without changing what the editor saves or sends to tools.
use super::*;

fn overview(
    ui: &mut Ui,
    project: &Project,
    extent: f64,
    beat: f64,
    name: &str,
    active: bool,
) -> (bool, Option<f64>) {
    let (row, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 62.), Sense::click_and_drag());
    let p = ui.painter();
    let accent = if active { MINT } else { SUB };
    fill(
        p,
        row,
        6,
        if active {
            mix(PANEL, MINT, 0.06)
        } else {
            PANEL
        },
    );
    border(
        p,
        row,
        6,
        if active {
            MINT
        } else if response.hovered() {
            SUB
        } else {
            RULE
        },
    );
    let left = row.left() + 13.;
    strong(
        p,
        pos2(left, row.center().y - 9.),
        Align2::LEFT_CENTER,
        name,
        13.,
        accent,
    );
    let tracks = &project.tracks;
    text(
        p,
        pos2(left, row.center().y + 10.),
        Align2::LEFT_CENTER,
        format!("{} tracks", tracks.len()),
        11.,
        SOFT,
    );
    let view = Rect::from_min_max(
        pos2(left + 109., row.top() + 6.),
        row.right_bottom() - vec2(8., 6.),
    );
    fill(p, view, 3, BG);
    let x = |b: f64| view.left() + (b / extent) as f32 * view.width();
    let height = (view.height() / tracks.len().max(1) as f32).min(10.);
    let data = p.with_clip_rect(view);
    if tracks.is_empty() {
        text(
            &data,
            view.center(),
            Align2::CENTER_CENTER,
            "No tracks",
            12.,
            SUB,
        );
    } else {
        let top = view.center().y - height * tracks.len() as f32 / 2.;
        for (i, t) in tracks.iter().enumerate() {
            let color = CATALOG[t.color];
            for clip in &t.clips {
                let face = mix(BG, color, if t.mute || clip.muted { 0.25 } else { 0.75 });
                fill(
                    &data,
                    box_at(
                        x(clip.beat),
                        top + i as f32 * height,
                        (x(clip.end()) - x(clip.beat) - 1.).max(1.),
                        (height - 1.).max(1.),
                    ),
                    1,
                    face,
                );
            }
        }
    }
    vline(&data, x(beat), view.top(), view.bottom(), TEXT);
    let select = response.clicked() || response.dragged();
    let seek = response
        .interact_pointer_pos()
        .filter(|pt| select && view.contains(*pt))
        .map(|pt| ((pt.x - view.left()) / view.width()) as f64 * extent);
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Select a version or click its timeline to seek");
    (select, seek)
}

impl Studio {
    pub(super) fn review_dialog(
        &mut self,
        ui: &mut Ui,
        alternate: &mut bool,
        accept: &mut bool,
    ) -> bool {
        let Some(draft) = self
            .live
            .as_ref()
            .and_then(|l| l.agent.review.as_ref()?.draft.as_ref())
        else {
            return true;
        };
        ui.set_width(600.);
        ui.spacing_mut().item_spacing = vec2(8., 7.);
        ui.horizontal(|ui| {
            ui.heading("Review agent edit");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {}  ·  Revision {}",
                        draft.changes.len(),
                        if draft.changes.len() == 1 {
                            "edit"
                        } else {
                            "edits"
                        },
                        self.session.revision()
                    ))
                    .color(SOFT)
                    .size(12.),
                );
            });
        });
        ui.add(Label::new(RichText::new(&draft.label).size(14.).strong().color(MINT)).truncate())
            .on_hover_text(&draft.label);
        let beat = self.beat().max(0.);
        let extent = self.p().end().max(draft.project.end()).max(1.);
        let (a, at) = overview(ui, self.p(), extent, beat, "A   Original", !*alternate);
        let (b, bt) = overview(ui, &draft.project, extent, beat, "B   Proposed", *alternate);
        let playing = self.playing();
        let mut play = ui.input(|i| i.key_pressed(Key::Space));
        let mut seek = at.or(bt);
        ui.horizontal(|ui| {
            if ui
                .button(RichText::new(if playing { "Pause" } else { "Play" }).strong())
                .clicked()
            {
                play = true;
            }
            if ui.button("From start").clicked() {
                seek = Some(0.);
            }
            muted(ui, "Choose A or B to compare. Click the timeline to seek.");
        });
        ui.separator();
        let height = (ui.ctx().content_rect().height() - 410.).clamp(74., 174.);
        ScrollArea::vertical()
            .id_salt("proposed actions")
            .max_height(height)
            .auto_shrink([false, true])
            .show_rows(ui, 27., draft.changes.len(), |ui, range| {
                for i in range {
                    let c = &draft.changes[i];
                    let (r, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::click());
                    let p = ui.painter();
                    if response.hovered() {
                        fill(p, r, 4, HOVER);
                    }
                    let x = r.left();
                    label_fit(
                        p,
                        box_at(x + 4., r.top(), 27., 27.),
                        &(i + 1).to_string(),
                        11.,
                        SUB,
                        false,
                    );
                    label_fit(
                        p,
                        box_at(x + 35., r.top(), 145., 27.),
                        &c.action,
                        12.5,
                        TEXT,
                        true,
                    );
                    label_fit(
                        p,
                        box_at(x + 185., r.top(), 159., 27.),
                        &c.object,
                        12.,
                        SOFT,
                        false,
                    );
                    label_fit(
                        p,
                        box_at(x + 354., r.top(), r.width() - 365., 27.),
                        &c.summary,
                        11.5,
                        SUB,
                        false,
                    );
                    if response.clicked() {
                        ui.ctx().copy_text(c.details.clone());
                    }
                    response.on_hover_ui(|ui| {
                        ui.set_max_width(405.);
                        ui.strong(&c.action);
                        ui.label(&c.summary);
                        ui.add(
                            Label::new(
                                RichText::new(c.details.chars().take(550).collect::<String>())
                                    .monospace()
                                    .size(11.5),
                            )
                            .wrap(),
                        );
                        muted(ui, "Click to copy the full operation");
                    });
                }
            });
        ui.separator();
        let mut close = false;
        ui.horizontal(|ui| {
            muted(
                ui,
                "Only Apply changes the project. Undo restores the original.",
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary(ui, "Apply") {
                    *accept = true;
                    close = true;
                }
                if ui.button("Decline").clicked() {
                    close = true;
                }
            });
        });
        if (a && *alternate) || (b && !*alternate) {
            *alternate = b;
            self.reload = true;
        }
        if play || seek.is_some() {
            let mut start = seek.unwrap_or(beat);
            if play && !playing && start >= extent {
                start = 0.;
            }
            self.audio.resume();
            let result =
                self.audio
                    .client
                    .transport(start.clamp(0., MAX_BEAT), playing != play, None);
            self.check(result);
        }
        close
    }
    pub(in crate::ui) fn finish_review(&mut self, accept: bool) {
        self.reload = true;
        let Some(review) = self.live.as_mut().and_then(|l| l.agent.review.as_mut()) else {
            return;
        };
        let result = review.decide(&mut self.session, accept);
        if self.check(result).is_some() {
            if accept {
                self.view.notes.clear();
                self.view.repair(self.session.project());
                self.notify("Agent edit applied · Undo to restore the previous version");
            } else {
                self.notify("Agent edit declined");
            }
        }
    }
}
