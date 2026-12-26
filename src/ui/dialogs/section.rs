use super::*;
use SectionAction::*;

pub(in crate::ui) struct Draft {
    range: Region,
    mode: SectionAction,
    bars: bool,
    error: Option<String>,
}

fn preview(ui: &mut Ui, project: &Project, d: &Draft) {
    let (frame, _) = ui.allocate_exact_size(vec2(ui.available_width(), 165.), Sense::hover());
    let p = ui.painter().clone();
    let range = d.range;
    let length = range.len();
    let end = project.end().max(range.end);
    let extent = match d.mode {
        Delete => end,
        _ => end + length,
    };
    let padding = length.max(project.bars().at(range.start).meter.bar());
    let from = (range.start - padding * 1.6).max(0.);
    let until = extent.min(range.end + 2.6 * padding);
    let left = frame.left() + 59.;
    let ppb = (frame.right() - left - 8.) / (until - from) as f32;
    let x = |beat: f64| left + ((beat - from) as f32) * ppb;
    let visible = project
        .tracks
        .iter()
        .filter(|t| !t.clips.is_empty())
        .count()
        .clamp(1, 32);
    let col = match d.mode {
        Repeat => MINT,
        Insert => AMBER,
        Delete => RED,
    };
    for (row, label) in ["Before", "After"].into_iter().enumerate() {
        let top = frame.top() + row as f32 * 87.;
        let r = box_at(left, top, frame.right() - left - 8., 78.);
        strong(
            &p,
            pos2(frame.left(), r.center().y),
            Align2::LEFT_CENTER,
            label,
            12.,
            if row == 0 { SOFT } else { col },
        );
        fill(&p, r, 4, BG);
        let painter = p.with_clip_rect(r);
        let area = r.shrink2(vec2(0., 6.));
        let height = area.height() / visible as f32;
        let draw = |source: Region, target: f64| {
            for (i, t) in project
                .tracks
                .iter()
                .filter(|t| !t.clips.is_empty())
                .take(visible)
                .enumerate()
            {
                let y = area.top() + i as f32 * height;
                for c in &t.clips {
                    let start = c.beat.max(source.start);
                    let end = c.end().min(source.end);
                    if start >= end {
                        continue;
                    }
                    let a = x(start - source.start + target);
                    let b = x(end - source.start + target);
                    if b < r.left() || a > r.right() {
                        continue;
                    }
                    let color = mix(
                        BG,
                        CATALOG[t.color],
                        if c.muted || t.mute { 0.24 } else { 0.70 },
                    );
                    fill(
                        &painter,
                        box_at(a + 0.5, y, (b - a - 1.).max(1.), (height - 1.6).max(1.)),
                        1,
                        color,
                    );
                }
            }
        };
        if row == 0 {
            draw(
                Region {
                    start: 0.,
                    end: MAX_BEAT,
                },
                0.,
            );
        } else {
            for (interval, target) in d.mode.layout(range) {
                draw(interval, target);
            }
        }
        let (a, b) = match (row, d.mode) {
            (1, Repeat) => (range.end, range.end + length),
            (1, Delete) => (range.start, range.start),
            _ => (range.start, range.end),
        };
        let highlight = box_at(x(a), top, (x(b) - x(a)).max(1.5), r.height());
        fill(&painter, highlight, 0, col.gamma_multiply(0.14));
        border(&painter, highlight, 0, col);
    }
}

impl Studio {
    pub(in crate::ui) fn section(&mut self, mode: SectionAction) {
        if self.locked() {
            self.notify("Stop recording before rearranging a section");
            return;
        }
        self.dialog = Some(Dialog::Section(Draft {
            range: self.p().cycle,
            mode,
            bars: true,
            error: None,
        }));
    }
    pub(super) fn section_dialog(&mut self, ui: &mut Ui, d: &mut Draft) -> bool {
        ui.set_width(490.);
        heading(ui, "Arrange a section");
        ui.horizontal(|ui| {
            for (mode, label) in [
                (Repeat, "Repeat section"),
                (Insert, "Insert silence"),
                (Delete, "Delete time"),
            ] {
                if ui.selectable_value(&mut d.mode, mode, label).clicked() {
                    d.error = None;
                }
            }
        });
        muted(
            ui,
            match d.mode {
                Repeat => {
                    "Copy this range across all tracks and shift later material to the right."
                }
                Insert => {
                    "Open a gap of this length at the start of the selected range on every track."
                }
                Delete => "Remove this range from every track and close the gap.",
            },
        );
        let bars = self.p().bars();
        let limit = bars.number(MAX_BEAT);
        ui.horizontal(|ui| {
            for (name, point) in [("Start", &mut d.range.start), ("End", &mut d.range.end)] {
                ui.label(name);
                let mut value = if d.bars { bars.number(*point) } else { *point };
                let bounds = if d.bars { 1.0..=limit } else { 0.0..=MAX_BEAT };
                if ui
                    .add_sized(
                        [76., 28.],
                        DragValue::new(&mut value)
                            .range(bounds)
                            .speed(if d.bars { 0.25 } else { 0.125 })
                            .max_decimals(5),
                    )
                    .changed()
                {
                    *point = if d.bars { bars.beat(value) } else { value };
                    d.error = None;
                }
            }
            ui.selectable_value(&mut d.bars, true, "Bars");
            ui.selectable_value(&mut d.bars, false, "Beats");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Use loop").clicked() {
                    d.range = self.p().cycle;
                    d.error = None;
                }
            });
        });
        let valid = d.range.validate().is_ok();
        if valid {
            preview(ui, self.p(), d);
            let count = bars.number(d.range.end) - bars.number(d.range.start);
            let seconds = self.p().timeline().duration(d.range.start, d.range.end);
            let timing = if d.mode == Insert {
                format!("{count:.2} bars   ·   {:.3} beats of space", d.range.len())
            } else {
                format!(
                    "{count:.2} bars   ·   {:.3} beats   ·   {seconds:.2} s",
                    d.range.len()
                )
            };
            ui.label(RichText::new(timing).color(MINT));
        } else {
            ui.allocate_space(vec2(ui.available_width(), 165.));
            ui.colored_label(AMBER, "Choose an end after the start.");
        }
        if let Some(message) = &d.error {
            ui.colored_label(AMBER, message);
        } else {
            muted(
                ui,
                "Includes takes, automation, markers, tempo and meter. One undo restores all tracks.",
            );
        }
        let label = match d.mode {
            Repeat => "Repeat section",
            Insert => "Insert silence",
            Delete => "Delete time",
        };
        let mut done = false;
        if action(ui, label, &mut done) && valid {
            match self.session.edit(label, |p| p.arrange(d.range, d.mode)) {
                Err(e) => d.error = Some(e.to_string()),
                Ok(()) => {
                    self.view.notes.clear();
                    self.view.take_set = None;
                    self.view.repair(self.session.project());
                    self.view.editor.fit(
                        self.view
                            .clip
                            .and_then(|id| self.session.project().clip(id).ok()),
                    );
                    let start = self.p().cycle.start;
                    self.refresh_graph();
                    self.seek(start);
                    let a = &mut self.view.arrangement;
                    if start < a.start || start >= a.start + a.span {
                        a.start = (start - 0.1 * a.span).max(0.);
                    }
                    self.notify(format!("{label}  ·  All tracks updated"));
                    done = true;
                }
            }
        }
        done
    }
}
