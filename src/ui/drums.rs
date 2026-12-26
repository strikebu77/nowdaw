//! A step view over ordinary MIDI notes. Off-grid notes and other pitches
//! remain in the clip when switching editors or editing a different row.
use super::*;

pub(super) const PAD: [(Key, u8, &str); 8] = [
    (Key::A, 36, "Kick"),
    (Key::S, 38, "Snare"),
    (Key::D, 39, "Clap"),
    (Key::F, 41, "Low tom"),
    (Key::G, 42, "Closed hat"),
    (Key::H, 46, "Open hat"),
    (Key::J, 51, "Ride"),
    (Key::K, 49, "Crash"),
];
const STEPS: usize = 16;

#[derive(Clone, Copy)]
enum Stroke {
    Paint {
        column: usize,
        key: u8,
        add: bool,
        velocity: u8,
    },
    Velocity {
        index: usize,
        start: u8,
    },
}
#[derive(Default)]
pub(super) struct Steps {
    pub roll: bool,
    page: usize,
    drag: Option<Stroke>,
}
impl Steps {
    pub fn reset(&mut self) {
        self.page = 0;
        self.cancel();
    }
    pub fn cancel(&mut self) {
        self.drag = None;
    }
}

#[derive(Clone, Copy)]
struct Page {
    step: f64,
    start: f64,
    end: f64,
    origin: f64,
}
impl Page {
    fn new(clip: &Clip, grid: f64, index: usize) -> Self {
        let start = clip.offset() + grid * index as f64 * STEPS as f64;
        Self {
            step: grid,
            start,
            end: clip.offset() + clip.length,
            origin: clip.offset(),
        }
    }
    fn column(&self, beat: f64) -> Option<usize> {
        if beat < self.start - 1e-8 || beat >= self.end {
            return None;
        }
        let col = ((beat - self.start) / self.step + 1e-8).floor() as usize;
        (col < STEPS).then_some(col)
    }
    fn beat(&self, col: usize) -> f64 {
        self.start + col as f64 * self.step
    }
    fn edit(
        &self,
        clip: &mut Clip,
        key: u8,
        range: std::ops::RangeInclusive<usize>,
        add: bool,
        velocity: u8,
    ) -> Result<()> {
        let notes = clip.notes_mut()?;
        let mut occupied = [false; STEPS];
        notes.retain(|n| {
            if n.key == key
                && let Some(col) = self.column(n.beat)
                && range.contains(&col)
            {
                occupied[col] = true;
                return add;
            }
            true
        });
        if add {
            for col in range {
                let beat = self.beat(col);
                if beat < self.end - 1e-8 && !occupied[col] {
                    notes.push(Note {
                        key,
                        beat,
                        velocity,
                        length: (self.step * 0.8).min(self.end - beat).max(MIN_BEAT),
                    });
                }
            }
        }
        Ok(())
    }
}
impl Studio {
    pub(super) fn is_kit(&self) -> bool {
        self.p()
            .tracks
            .iter()
            .any(|t| t.id == self.view.track && t.instrument.voice == Voice::Drums)
    }
    pub(super) fn drum_key(&self, key: Key) -> Option<u8> {
        if !self.is_kit() {
            return None;
        }
        PAD.iter().find(|p| p.0 == key).map(|p| p.1)
    }
    pub(super) fn drum_controls(&mut self, ui: &mut Ui, right: f32, y: f32, id: Id) {
        let Ok(c) = self.p().clip(id) else { return };
        let pages = (c.length / (self.view.grid * STEPS as f64) - 1e-10)
            .ceil()
            .max(1.) as usize;
        let page = self.view.drums.page.min(pages - 1);
        self.view.drums.page = page;
        let x = right - 232.;
        if btn(
            ui,
            center(x - 61., y, 28., 26.),
            ic::CARET_LEFT,
            "Previous 16 steps",
            false,
        )
        .clicked()
        {
            self.view.drums.page = page.saturating_sub(1);
        }
        mono(
            ui.painter(),
            pos2(x, y),
            Align2::CENTER_CENTER,
            format!("{} / {}", page + 1, pages),
            11.5,
            SOFT,
        );
        if btn(
            ui,
            center(x + 61., y, 28., 26.),
            ic::CARET_RIGHT,
            "Next 16 steps",
            false,
        )
        .clicked()
        {
            self.view.drums.page = (page + 1).min(pages - 1);
        }
        if btn(
            ui,
            center(right - 87., y, 28., 26.),
            ic::FADERS,
            "Clip settings",
            false,
        )
        .clicked()
        {
            self.clip_settings(id);
        }
        if right > 1010.
            && button(
                ui,
                center(x - 151., y, 116., 27.),
                ic::REPEAT,
                "Loop clip",
                false,
                "Loop the selected clip",
            )
            .clicked()
        {
            self.cycle_selection();
        }
    }

    pub(super) fn drum_grid(&mut self, ui: &mut Ui, r: Rect, c: &Clip) {
        let p = ui.painter().clone();
        let color = self.color();
        let top = r.top() + 28.;
        let left = r.left() + self.header_width;
        let row = (r.bottom() - top - 5.) / PAD.len() as f32;
        let width = (r.right() - left - 8.) / STEPS as f32;
        let area = box_at(left, top, width * STEPS as f32, row * PAD.len() as f32);
        let page = Page::new(c, self.view.grid, self.view.drums.page);
        let cursor = self.beat() - c.beat + page.origin;
        let current = page.column(cursor);
        let mut matrix = [[None; STEPS]; 8];
        for (i, n) in c.notes().iter().enumerate() {
            if let Some(col) = page.column(n.beat)
                && let Some(idx) = PAD.iter().position(|pad| pad.1 == n.key)
            {
                matrix[idx][col] = Some((i, n.velocity));
            }
        }
        fill(&p, r, 0, BG);
        fill(
            &p,
            box_at(r.left(), r.top(), self.header_width - 6., r.height()),
            0,
            PANEL,
        );
        strong(
            &p,
            pos2(r.left() + 18., r.top() + 14.),
            Align2::LEFT_CENTER,
            "Drum kit",
            12.,
            SOFT,
        );
        text(
            &p,
            pos2(left - 23., r.top() + 14.),
            Align2::RIGHT_CENTER,
            "MIDI",
            10.,
            SUB,
        );
        for col in 0..STEPS {
            let at = page.beat(col);
            let x = left + width * col as f32;
            let tick = box_at(x, r.top(), width, 26.);
            if at >= page.end - 1e-8 {
                continue;
            }
            let active = current == Some(col);
            if active {
                fill(
                    &p,
                    box_at(x + 1., r.top(), width - 2., r.height() - 1.),
                    3,
                    tint(MINT, 24),
                );
                fill(&p, box_at(x + 3., top - 4., width - 6., 2.), 1, MINT);
            }
            mono(
                &p,
                tick.center(),
                Align2::CENTER_CENTER,
                format!("{:02}", col + 1),
                11.5,
                if active {
                    MINT
                } else if col % 4 == 0 {
                    TEXT
                } else {
                    SUB
                },
            );
            if hit(ui, tick, ("drum seek", col), "Seek to step").clicked() {
                self.seek(c.beat + at - page.origin);
            }
        }
        for (i, (key, pitch, name)) in PAD.into_iter().enumerate() {
            let y = top + row * i as f32;
            let side = box_at(r.left() + 9., y, self.header_width - 23., row);
            let pad = hit(
                ui,
                side,
                ("pad", pitch),
                "Audition drum · Right-click to edit sample",
            );
            let mapped = self
                .p()
                .track(self.view.track)
                .ok()
                .and_then(|t| t.instrument.pads.get(&pitch))
                .and_then(|pad| self.p().assets.get(&pad.asset))
                .map(|s| format!("{:02}  ·  {}", i + 1, s.name));
            if pad.secondary_clicked() {
                self.edit_zone(self.view.track, Some(pitch));
            }
            let pressed = self.key_down(pitch);
            if pressed || pad.hovered() {
                fill(
                    &p,
                    side.shrink(1.),
                    4,
                    if pressed { tint(color, 55) } else { HOVER },
                );
            }
            let mid = side.center().y;
            let size = row.min(21.);
            let chip = center(r.left() + 28., mid, 24., size - 1.);
            fill(&p, chip, 3, if pressed { color } else { RAISED });
            mono(
                &p,
                chip.center(),
                Align2::CENTER_CENTER,
                key.name(),
                size.min(11.),
                if pressed { INK } else { SOFT },
            );
            label_fit(
                &p,
                box_at(r.left() + 53., y, self.header_width - 103., row),
                mapped.as_deref().unwrap_or(name),
                12.5f32.min(row - 0.8),
                if pressed { color } else { TEXT },
                true,
            );
            mono(
                &p,
                pos2(left - 23., mid),
                Align2::RIGHT_CENTER,
                pitch.to_string(),
                11f32.min(size),
                SUB,
            );
            if pad.clicked() {
                self.preview(
                    pitch,
                    if ui.input(|i| i.modifiers.shift) {
                        125
                    } else {
                        96
                    },
                );
            }
            for (col, step) in matrix[i].iter().enumerate() {
                let x = left + col as f32 * width;
                let cell = box_at(x, y, width, row).shrink2(vec2(2.4, (row * 0.09).clamp(1., 3.)));
                let valid = page.beat(col) < page.end - 1e-8;
                let bg = if !valid {
                    PANEL
                } else if (col / 4) % 2 == 0 {
                    rgb(0x2d323d)
                } else {
                    rgb(0x232730)
                };
                if let Some((_, velocity)) = step {
                    let v = *velocity as f32 / 127.;
                    fill(&p, cell, 4, mix(bg, color, 0.26 + 0.74 * v));
                    if row >= 18. {
                        let indicator = box_at(
                            cell.left() + 5.,
                            cell.bottom() - 5.,
                            (cell.width() - 10.) * v,
                            2.,
                        );
                        fill(&p, indicator, 1, tint(INK, 175));
                    }
                } else {
                    fill(
                        &p,
                        cell,
                        4,
                        if current == Some(col) {
                            mix(bg, MINT, 0.14)
                        } else {
                            bg
                        },
                    );
                }
                if valid && ui.rect_contains_pointer(cell) {
                    border(&p, cell, 4, TEXT);
                }
            }
        }
        let grid = ui.interact(area, ui.id().with(("drums", c.id)), Sense::click_and_drag());
        if grid.hovered() {
            self.hint="Click to toggle   ·   Drag across steps to paint   ·   Shift-click for accent   ·   Shift-drag up or down for velocity".into();
        }
        let column = |x: f32| (((x - left) / width) as usize).min(STEPS - 1);
        let id = c.id;
        let click = grid.clicked() || grid.secondary_clicked();
        if (grid.drag_started() || click)
            && let Some(pos) = ui
                .input(|i| i.pointer.press_origin())
                .or_else(|| grid.interact_pointer_pos())
        {
            self.view.focus = Focus::Notes;
            self.view.notes.clear();
            let col = column(pos.x);
            let index = (((pos.y - top) / row) as usize).min(PAD.len() - 1);
            let key = PAD[index].1;
            let old = matrix[index][col];
            let accent = ui.input(|i| i.modifiers.shift);
            let velocity = if accent {
                124
            } else {
                self.view.editor.default_velocity
            };
            let add = old.is_none() && !grid.secondary_clicked() && self.view.tool != Tool::Erase;
            if page.beat(col) < page.end - 1e-8 {
                if accent && let Some((index, start)) = old {
                    if click {
                        let value = if start > 112 { 96 } else { 124 };
                        self.edit("Accent drum", |p| {
                            p.clip_mut(id)?.notes_mut()?[index].velocity = value;
                            Ok(())
                        });
                        self.preview(key, value);
                    } else {
                        self.view.drums.drag = Some(Stroke::Velocity { index, start });
                    }
                } else if click {
                    if old.is_some() || add {
                        self.edit("Toggle drum", |p| {
                            page.edit(p.clip_mut(id)?, key, col..=col, add, velocity)
                        });
                    }
                    if add {
                        self.preview(key, velocity)
                    }
                } else {
                    self.view.drums.drag = Some(Stroke::Paint {
                        column: col,
                        key,
                        add,
                        velocity,
                    });
                    if add {
                        self.preview(key, velocity)
                    }
                }
            }
        }
        if grid.dragged()
            && let Some(pos) = grid.interact_pointer_pos()
        {
            match self.view.drums.drag {
                Some(Stroke::Paint {
                    column: from,
                    key,
                    add,
                    velocity,
                }) => {
                    let to = column(pos.x);
                    self.drag("Paint drum steps", |p| {
                        page.edit(
                            p.clip_mut(id)?,
                            key,
                            from.min(to)..=from.max(to),
                            add,
                            velocity,
                        )
                    });
                }
                Some(Stroke::Velocity { index, start }) => {
                    let change = grid.total_drag_delta().unwrap_or_default().y;
                    let vel = (start as f32 - change).clamp(1., 127.) as u8;
                    self.hint = format!("Velocity  {vel}");
                    self.drag("Set drum velocity", |p| {
                        let n = p
                            .clip_mut(id)?
                            .notes_mut()?
                            .get_mut(index)
                            .context("note no longer exists")?;
                        n.velocity = vel;
                        Ok(())
                    });
                }
                None => (),
            }
        }
        if grid.drag_stopped() {
            self.view.drums.cancel();
        }
    }
}
