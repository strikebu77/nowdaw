use super::*;
use dialogs::Name;

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Move,
    Left,
    Right,
    FadeIn,
    FadeOut,
}
#[derive(Clone, Copy)]
enum Drag {
    Clip {
        clip: Id,
        edge: Edge,
        copy: bool,
    },
    Draw {
        track: Id,
        beat: f64,
        id: Option<Id>,
    },
    Box {
        from: Pos2,
    },
    Point {
        track: Id,
        index: Option<usize>,
    },
    Range {
        start: bool,
        end: bool,
        beat: f64,
    },
    Seek,
    Marker {
        index: usize,
        original: f64,
    },
}
pub(super) struct Arrangement {
    pub start: f64,
    pub span: f64,
    pub scroll_to: Id,
    vertical: f32,
    drag: Option<Drag>,
    last_menu: Option<(Id, Option<Id>, f64)>,
}
impl Default for Arrangement {
    fn default() -> Self {
        Self {
            start: 0.,
            span: 64.,
            scroll_to: 0,
            vertical: 0.,
            drag: None,
            last_menu: None,
        }
    }
}
impl Arrangement {
    pub fn cancel(&mut self) {
        self.drag = None;
    }
    pub fn zoom(&mut self, scale: f64, at: f64) {
        let span = (self.span * scale).clamp(2., 8192.);
        self.start = (self.start + (self.span - span) * at).max(0.);
        self.span = span;
    }
}
#[derive(Clone, Copy)]
struct Grid {
    r: Rect,
    first: f64,
    ppb: f32,
    row: f32,
    scroll: f32,
}
impl Grid {
    fn x(self, beat: f64) -> f32 {
        self.r.left() + ((beat - self.first) * self.ppb as f64) as f32
    }
    fn time(self, x: f32) -> f64 {
        (self.first + (x - self.r.left()) as f64 / self.ppb as f64).max(0.)
    }
    fn y(self, i: usize) -> f32 {
        self.r.top() + self.row * i as f32 - self.scroll
    }
    fn at(self, y: f32) -> usize {
        ((y - self.r.top() + self.scroll) / self.row) as usize
    }
    fn row(self, i: usize) -> Rect {
        box_at(self.r.left(), self.y(i), self.r.width(), self.row)
    }
    fn clip(self, i: usize, c: &Clip) -> Rect {
        let w = (self.ppb * c.length as f32).max(4.);
        box_at(
            self.x(c.beat) + 1.2,
            self.y(i) + 3.5,
            (w - 2.4).max(2.),
            self.row - 7.,
        )
    }
    fn value(self, idx: usize, lane: Target, y: f32) -> f32 {
        let [lo, hi] = lane.range();
        let k = ((self.y(idx) + self.row - 8. - y) / (self.row - 16.)).clamp(0., 1.);
        lo + (hi - lo) * k
    }
    fn point(self, idx: usize, lane: Target, beat: f64, value: f32) -> Pos2 {
        let [lo, hi] = lane.range();
        let k = ((value - lo) / (hi - lo)).clamp(0., 1.);
        pos2(
            self.x(beat),
            self.y(idx) + self.row - 8. - k * (self.row - 16.),
        )
    }
}
impl Studio {
    pub(super) fn arrange(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        let left = r.left() + self.header_width;
        let ruler = box_at(left, r.top(), r.right() - left, 43.);
        let insert_height =
            if matches!(self.view.automation, Some(Target::Insert { .. })) && r.height() >= 148. {
                (r.height() * 0.22).clamp(58., 92.)
            } else {
                0.
            };
        let body = Rect::from_min_max(
            pos2(left, ruler.bottom() + insert_height),
            r.right_bottom() - vec2(0., 9.),
        );
        if !body.is_positive() {
            return;
        }
        let n = self.p().tracks.len();
        let row = (body.height() / n.max(1) as f32).clamp(52., 82.);
        let max_y = (n as f32 * row - body.height()).max(0.);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if let Some(pos) = pointer.filter(|pos| r.contains(*pos))
            && !Popup::is_any_open(ui.ctx())
            && self.dialog.is_none()
        {
            let (delta, zoom, modifiers) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
            let anchor = ((pos.x - body.left()) / body.width()).clamp(0., 1.) as f64;
            let arr = &mut self.view.arrangement;
            if zoom != 1. {
                arr.zoom(1. / zoom as f64, anchor);
            } else if modifiers.alt || ruler.contains(pos) {
                arr.zoom((1. + delta.y as f64 * 0.004).clamp(0.7, 1.3), anchor);
            } else {
                arr.vertical -= delta.y;
            }
            if delta.x != 0. {
                arr.start = (arr.start - delta.x as f64 * arr.span / body.width() as f64).max(0.);
                self.view.follow = false;
            }
        }
        let beat = self.beat();
        let follow = self.view.follow && self.playing();
        let total = {
            let last = self.p().end().max(beat + 4.).max(self.p().cycle.end);
            last + self.bar_shift(last, 4.)
        };
        let arr = &mut self.view.arrangement;
        if arr.scroll_to != 0 {
            if let Some(i) = self
                .session
                .project()
                .tracks
                .iter()
                .position(|t| t.id == arr.scroll_to)
            {
                arr.vertical = row * (i + 1) as f32 - body.height();
            }
            arr.scroll_to = 0;
        }
        arr.vertical = arr.vertical.clamp(0., max_y);
        if follow && (beat > arr.start + arr.span || beat < arr.start - 0.01) {
            arr.start = (beat - 0.04 * arr.span).max(0.);
        }
        if !follow {
            arr.start = arr.start.min(total.max(arr.span));
        }
        let grid = Grid {
            r: body,
            first: arr.start,
            ppb: body.width() / arr.span as f32,
            row,
            scroll: arr.vertical,
        };
        self.master_row(
            ui,
            box_at(r.left(), r.top(), self.header_width, ruler.height()),
        );
        self.ruler(ui, ruler, grid);
        if insert_height > 0. {
            let lane = Grid {
                r: box_at(left, ruler.bottom(), body.width(), insert_height),
                row: insert_height,
                scroll: 0.,
                ..grid
            };
            self.insert_curve(ui, lane);
        }
        let pp = p.with_clip_rect(body);
        let heads = Rect::from_min_max(pos2(r.left(), body.top()), body.left_bottom());
        fill(&p, heads, 0, PANEL);
        fill(&pp, body, 0, BG);
        let indices: Vec<_> = (0..n).filter(|&i| body.intersects(grid.row(i))).collect();
        for &idx in &indices {
            let t = &self.p().tracks[idx];
            let base = if idx % 2 == 0 {
                rgb(0x17191f)
            } else {
                rgb(0x14161b)
            };
            let col = if self.view.track == t.id {
                mix(base, CATALOG[t.color], 0.055)
            } else {
                base
            };
            fill(&pp, grid.row(idx), 0, col);
            hline(&pp, body.left(), body.right(), grid.y(idx + 1) - 1., LINE);
        }
        self.grid(&pp, grid);
        let hover = pointer.filter(|pt| {
            body.contains(*pt) && self.dialog.is_none() && !Popup::is_any_open(ui.ctx())
        });
        let audible = self.p().audibility();
        for &idx in &indices {
            let t = &self.p().tracks[idx];
            let active = audible[idx];
            let color = CATALOG[t.color];
            if t.is_bus() && self.view.automation.is_none() {
                let lane = grid.row(idx);
                let members = self.p().tracks.iter().filter(|s| s.output == t.id);
                let n = members.clone().count();
                fill(
                    &pp,
                    lane.shrink2(vec2(0., 2.)),
                    0,
                    mix(BAR, color, if active { 0.06 } else { 0.02 }),
                );
                let names = members
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join("   ·   ");
                let line = if n == 0 {
                    "Double-click to choose inputs".into()
                } else {
                    format!("{}  →  {}", names, t.name)
                };
                icon(
                    &pp,
                    pos2(body.left() + 20., lane.center().y),
                    ic::STACK,
                    18.,
                    color,
                );
                label_fit(
                    &pp,
                    box_at(
                        body.left() + 39.,
                        lane.center().y - 12.,
                        body.width() - 54.,
                        24.,
                    ),
                    &line,
                    12.,
                    if active { SOFT } else { SUB },
                    true,
                );
            }
            for c in t
                .clips
                .iter()
                .filter(|c| !self.view.clips.contains(&c.id))
                .chain(t.clips.iter().filter(|c| self.view.clips.contains(&c.id)))
            {
                let clip = grid.clip(idx, c);
                if !body.intersects(clip) {
                    continue;
                }
                let sel = self.view.clips.contains(&c.id);
                let highlight = hover.is_some_and(|pt| clip.contains(pt));
                let cc = if active && !c.muted {
                    color
                } else {
                    mix(BAR, color, 0.38)
                };
                render_clip(&pp, clip, self.p(), c, cc, sel, highlight);
            }
            if let Some(Target::Mix(lane)) = self.view.automation {
                let rr = grid.row(idx);
                fill(&pp, rr, 0, tint(BG, 162));
                self.draw_curve(&pp, grid, idx, Target::Mix(lane), t.id, color);
            }
            if let Some(take) = &self.take
                && t.armed
                && beat > take.start
            {
                let rr = box_at(
                    grid.x(take.start),
                    grid.y(idx) + 3.,
                    ((beat - take.start) as f32 * grid.ppb).max(3.),
                    row - 6.,
                );
                fill(&pp, rr, 4, mix(BAR, RED, 0.32));
                border(&pp, rr, 4, RED);
                if t.is_audio()
                    && let Some((frames, waveform)) = take.audio(t.input_pair)
                    && !frames.is_empty()
                {
                    let visible = rr.intersect(body);
                    let first = take.repeats.map_or(0, |range| {
                        let timeline = self.p().timeline();
                        let rate = self.audio.client.rate;
                        let n = (timeline.frame(range.end, rate)
                            - timeline.frame(range.start, rate))
                        .max(1) as usize;
                        (frames.len() - 1) / n * n
                    });
                    let step = (frames.len() - first) as f64 / rr.width().max(1.) as f64;
                    for x in visible.left().floor() as i32..visible.right().ceil() as i32 {
                        let start = first as f64 + (x as f32 - rr.left()) as f64 * step;
                        let [lo, hi] = waveform.peak(
                            frames,
                            start as usize,
                            (start + step).ceil() as usize,
                            t.input,
                        );
                        let mid = rr.center().y;
                        let height = rr.height() * 0.46;
                        vline(
                            &pp,
                            x as f32,
                            mid - hi.min(1.) * height,
                            mid - lo.max(-1.) * height,
                            RED,
                        );
                    }
                } else if t.is_instrument()
                    && let Some(lane) = take.midi_lane(t.midi_channel)
                {
                    let now = self.audio.client.record_beat();
                    let offset = take
                        .repeats
                        .map_or(0., |r| ((now - beat) / r.len()).round().max(0.) * r.len());
                    let visible = rr.intersect(body);
                    let notes = lane.preview(take.start, now).filter(|n| n.end() > offset);
                    let label = if t.midi_channel == 0 {
                        "MIDI".to_owned()
                    } else {
                        format!("Ch {}", t.midi_channel)
                    };
                    let painter = pp.with_clip_rect(visible);
                    if visible.width() > 40. {
                        label_fit(
                            &painter,
                            box_at(
                                visible.left() + 5.,
                                rr.top() + 1.,
                                visible.width() - 10.,
                                15.,
                            ),
                            &label,
                            10.6,
                            mix(RED, TEXT, 0.65),
                            true,
                        );
                    }
                    let data = Rect::from_min_max(
                        pos2(rr.left(), rr.top() + 16.),
                        rr.right_bottom() - vec2(0., 3.),
                    );
                    if visible.is_positive() && data.is_positive() {
                        draw_notes(&painter, data, notes, offset, grid.ppb, mix(RED, TEXT, 0.5));
                    }
                } else {
                    label_fit(&pp, rr.shrink(5.), "Recording…", 11., RED, true);
                }
            }
        }
        ui.scope_builder(UiBuilder::new().max_rect(heads), |ui| {
            ui.set_clip_rect(heads);
            for &idx in &indices {
                if idx < self.p().tracks.len() {
                    self.track_header(
                        ui,
                        box_at(heads.left(), grid.y(idx), heads.width(), row),
                        idx,
                    );
                }
            }
        });
        if n == 0 {
            let middle = body.center();
            strong(
                &pp,
                middle - vec2(0., 30.),
                Align2::CENTER_CENTER,
                "Start an arrangement",
                18.,
                TEXT,
            );
            text(
                &pp,
                middle - vec2(0., 5.),
                Align2::CENTER_CENTER,
                "Drop audio or MIDI here, or add a track to record.",
                13.,
                SUB,
            );
            let add = button(
                ui,
                center(middle.x - 73., middle.y + 32., 133., 32.),
                ic::PLUS,
                "Add track",
                true,
                "Add track",
            );
            popup(&add, 208., |ui| self.add_menu(ui));
            if button(
                ui,
                center(middle.x + 72., middle.y + 32., 133., 32.),
                ic::FILE_AUDIO,
                "Import",
                false,
                "Import files",
            )
            .clicked()
            {
                self.import_dialog();
            }
        } else {
            self.timeline_input(ui, grid);
        }
        let start = grid.x(beat);
        if start >= body.left() - 0.1 && start <= body.right() {
            let clip = p.with_clip_rect(Rect::from_min_max(
                ruler.left_top() - vec2(6., 0.),
                body.right_bottom(),
            ));
            playhead(
                &clip,
                start,
                ruler.top() + 20.,
                body.bottom(),
                if self.locked() { RED } else { TEXT },
            );
        }
        vline(&p, body.left() - 1., r.top(), body.bottom(), LINE);
        let bar = box_at(left, body.bottom(), body.width(), 9.);
        fill(&p, box_at(r.left(), body.bottom(), r.width(), 9.), 0, LINE);
        let arr = &mut self.view.arrangement;
        let range = total.max(arr.span + arr.start);
        let thumb = box_at(
            left + body.width() * (arr.start / range) as f32,
            bar.top() + 2.,
            (body.width() * (arr.span / range) as f32).max(15.),
            5.,
        );
        let scroll = ui
            .interact(
                bar,
                ui.id().with("timeline scroll"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::Grab);
        fill(&p, thumb, 3, if scroll.hovered() { SUB } else { RULE });
        if scroll.dragged() {
            arr.start = (arr.start + scroll.drag_delta().x as f64 * range / body.width() as f64)
                .clamp(0., (total - arr.span).max(0.));
            self.view.follow = false;
        }
        if scroll.clicked()
            && let Some(pos) = scroll.interact_pointer_pos()
        {
            arr.start =
                ((pos.x - left) as f64 * range / body.width() as f64 - arr.span / 2.).max(0.);
        }
        if max_y > 0. {
            let area = box_at(r.right() - 7., body.top(), 7., body.height());
            let v = ui.interact(area, ui.id().with("track scroll"), Sense::drag());
            let scale = body.height() / (max_y + body.height());
            fill(
                &p,
                box_at(
                    area.left() + 1.,
                    area.top() + arr.vertical * scale,
                    5.,
                    area.height() * scale,
                ),
                2,
                if v.hovered() { SOFT } else { DIM },
            );
            if v.dragged() {
                arr.vertical = (arr.vertical + v.drag_delta().y / scale).clamp(0., max_y);
            }
        }
    }
    fn grid(&self, p: &Painter, g: Grid) {
        guides::lines(
            self.p().bars(),
            g.first,
            g.time(g.r.right()),
            g.ppb,
            9.,
            true,
            |line| {
                let down = line.pulse == 1;
                let col = if line.change.is_some() {
                    mix(MINT, BG, 0.65)
                } else if down && (line.bar - 1) % 4 == 0 {
                    RULE
                } else if down {
                    EDGE
                } else {
                    rgb(0x21242b)
                };
                vline(p, g.x(line.beat), g.r.top(), g.r.bottom(), col);
            },
        );
    }
}
impl Studio {
    fn master_row(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter();
        let resp = hit(ui, r, "master channel", "View master inserts");
        fill(p, r, 0, if resp.hovered() { RAISED } else { PANEL });
        let y = r.center().y;
        icon(p, pos2(r.left() + 25., y), ic::SPEAKER_HIGH, 17., SUB);
        strong(
            p,
            pos2(r.left() + 43., y),
            Align2::LEFT_CENTER,
            "Master",
            12.5,
            SOFT,
        );
        meter(
            p,
            box_at(r.left() + 104., y - 6., r.width() - 172., 12.),
            self.peaks[MAX_TRACKS],
            false,
        );
        text(
            p,
            pos2(r.right() - 13., y),
            Align2::RIGHT_CENTER,
            fmt_db(self.p().master_db),
            11.,
            SUB,
        );
        hline(p, r.left(), r.right(), r.bottom() - 1., LINE);
        if resp.clicked() {
            self.view.master = true;
            self.view.fx_index = 0;
            self.view.pane(Pane::Devices);
        }
    }
    fn track_header(&mut self, ui: &mut Ui, r: Rect, index: usize) {
        let p = ui.painter().clone();
        let t = &self.p().tracks[index];
        let beat = self.beat();
        let (id, volume, pan) = (t.id, t.value(Lane::Volume, beat), t.value(Lane::Pan, beat));
        let automated = !t.automation[Lane::Volume as usize].is_empty();
        let c = CATALOG[t.color];
        let selected = self.view.track == id && !self.view.master;
        let y = r.center().y;
        let x = r.left();
        let header = ui.interact(r, ui.id().with(("header", id)), Sense::click_and_drag());
        let background = if selected {
            mix(BAR, c, 0.12)
        } else if header.hovered() {
            BAR
        } else {
            PANEL
        };
        fill(&p, r, 0, background);
        hline(&p, r.left(), r.right(), r.bottom() - 1., LINE);
        fill(
            &p,
            box_at(x, r.top(), if selected { 3.5 } else { 2. }, r.height() - 1.),
            0,
            if selected { c } else { mix(PANEL, c, 0.62) },
        );
        mono(
            &p,
            pos2(x + 16., y),
            Align2::CENTER_CENTER,
            format!("{:02}", index + 1),
            10.5,
            if selected { c } else { DIM },
        );
        let tile = center(x + 43., y, 29., 29.);
        fill(&p, tile, 7, mix(background, c, 0.11));
        let glyph = if t.name == "Drums" {
            ic::EQUALIZER
        } else {
            voice_icon(t.instrument.voice)
        };
        icon(&p, tile.center(), glyph, 19., c);
        let h = (r.height() * 0.19).min(13.);
        let name = box_at(x + 68., y - h - 10., r.width() - 100., 21.);
        label_fit(
            &p,
            name,
            &t.name,
            12.7,
            if t.mute { SUB } else { TEXT },
            true,
        );
        let by = y + h;
        let bus = t.is_bus();
        let states = [t.mute, t.solo, t.armed];
        for i in 0..3 {
            let area = center(x + 78. + i as f32 * 24., by, 21., 18.);
            if i == 2 && bus {
                if btn(ui, area, ic::STACK, "Manage bus inputs", false).clicked() {
                    self.open_routing(id);
                }
                continue;
            }
            let active = states[i];
            let response = hit(
                ui,
                area,
                (id, "mix", i),
                ["Mute", "Solo", "Arm for recording"][i],
            );
            let accent = [AMBER, MINT, RED][i];
            let bg = if active {
                accent
            } else if response.hovered() {
                HOVER
            } else {
                mix(background, TEXT, 0.075)
            };
            fill(&p, area, 4, bg);
            if i == 2 {
                p.circle_filled(area.center(), 3.4, if active { INK } else { RED });
            } else {
                strong(
                    &p,
                    area.center(),
                    Align2::CENTER_CENTER,
                    if i == 0 { "M" } else { "S" },
                    10.5,
                    if active { INK } else { SOFT },
                );
            }
            if response.clicked() {
                self.toggle_channel(id, i);
            }
        }
        let pan_x = r.right() - 34.;
        let slider = box_at(x + 146., by - 8., (pan_x - x - 162.).max(17.), 16.);
        let line = center(slider.center().x, by, slider.width(), 3.);
        let gain = ui
            .interact(
                slider,
                ui.make_persistent_id((id, "level")),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text(format!(
                "Volume  {}{}",
                fmt_db(volume),
                if automated { "  ·  Automated" } else { "" }
            ));
        fill(&p, line, 1, LINE);
        let frac = ((volume + 60.) / 66.).clamp(0., 1.).powf(1.7);
        fill(
            &p,
            box_at(line.left(), line.top(), line.width() * frac, 3.),
            1,
            mix(c, TEXT, 0.12),
        );
        fill(
            &p,
            center(slider.left() + line.width() * frac, by, 4., 10.),
            2,
            if gain.hovered() {
                TEXT
            } else if automated {
                MINT
            } else {
                SOFT
            },
        );
        if gain.double_clicked() {
            self.mix_change(id, Lane::Volume, 0.);
        } else if gain.is_pointer_button_down_on()
            && let Some(pt) = gain.interact_pointer_pos()
        {
            let v = ((pt.x - slider.left()) / slider.width()).clamp(0., 1.);
            let level = if v < 0.01 {
                -90.
            } else {
                66. * v.powf(1. / 1.7) - 60.
            };
            self.mix_change(id, Lane::Volume, level);
            self.hint = fmt_db(level);
        }
        let pos = pos2(pan_x, by);
        let control = ui
            .interact(
                center(pos.x, pos.y, 20., 19.),
                ui.id().with(("pan", id)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeVertical)
            .on_hover_text(format!("Pan  {}", fmt_pan(pan)));
        dial(&p, pos, 7.2, 0.5 + pan / 2., c, true);
        if control.double_clicked() {
            self.mix_change(id, Lane::Pan, 0.);
        } else if control.dragged() {
            let v = (pan + (control.drag_delta().x - control.drag_delta().y) / 60.).clamp(-1., 1.);
            self.mix_change(id, Lane::Pan, v);
            self.hint = fmt_pan(v);
        }
        meter(
            &p,
            box_at(r.right() - 15., r.top() + 9., 6., r.height() - 18.),
            self.peaks[index],
            true,
        );
        let dots = hit(
            ui,
            center(pan_x, y - h, 21., 18.),
            ("track menu", id),
            "Track options",
        );
        icon(
            &p,
            dots.rect.center(),
            ic::DOTS_THREE,
            16.,
            if dots.hovered() { TEXT } else { SUB },
        );
        popup(&dots, 208., |ui| self.track_menu(ui, id));
        if header.clicked() || header.secondary_clicked() {
            self.view.select_track(id);
        }
        if header.double_clicked() {
            self.view.select_track(id);
            self.rename(Name::Track(id));
        }
        if header.dragged()
            && let Some(pt) = header.interact_pointer_pos()
        {
            let dest = (index as isize + ((pt.y - r.center().y) / r.height()).round() as isize)
                .clamp(0, self.p().tracks.len() as isize - 1) as usize;
            let y = r.top()
                + (dest as f32 - index as f32 + if dest > index { 1. } else { 0. }) * r.height();
            p.line_segment(
                [pos2(r.left(), y), pos2(r.right(), y)],
                Stroke::new(2., MINT),
            );
        }
        if header.drag_stopped()
            && let Some(pt) = header.interact_pointer_pos()
            && !self.p().tracks.is_empty()
        {
            let dest = (index as isize + ((pt.y - r.center().y) / r.height()).round() as isize)
                .clamp(0, self.p().tracks.len() as isize - 1) as usize;
            if dest != index {
                self.command(
                    "Reorder track",
                    Edit::MoveTrack {
                        track: id,
                        index: dest,
                    },
                );
            }
        }
        header.context_menu(|ui| self.track_menu(ui, id));
    }
    pub(super) fn toggle_channel(&mut self, id: Id, which: usize) {
        self.edit(["Mute", "Solo", "Record arm"][which], |p| {
            let t = p.track_mut(id)?;
            match which {
                0 => t.mute = !t.mute,
                1 => t.solo = !t.solo,
                _ => t.armed = !t.armed,
            }
            Ok(())
        });
    }
    pub(super) fn track_menu(&mut self, ui: &mut Ui, id: Id) {
        ui.set_min_width(196.);
        if menu(ui, ic::PENCIL_SIMPLE, "Rename", "") {
            self.rename(Name::Track(id));
        }
        if menu(ui, ic::COPY, "Duplicate track", "") {
            self.view.select_track(id);
            self.paste(true);
        }
        if menu(ui, ic::PLUG, "Devices & effects", "") {
            self.view.select_track(id);
            self.view.pane(Pane::Devices);
        }
        ui.menu_button("Route output", |ui| {
            ui.set_min_width(204.);
            self.output_menu(ui, id);
        });
        if self.p().track(id).is_ok_and(Track::is_bus) && menu(ui, ic::STACK, "Manage inputs", "") {
            self.open_routing(id);
        }
        if menu(ui, ic::FADERS, "Open mixer", "") {
            self.view.select_track(id);
            self.view.pane(Pane::Mixer);
        }
        if menu(ui, ic::WAVEFORM, "Bounce in place…", "") {
            self.view.select_track(id);
            self.dialog = Some(Dialog::BounceTrack(id, 2.));
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            for (i, color) in CATALOG.iter().enumerate() {
                let (r, response) = ui.allocate_exact_size(vec2(16., 21.), Sense::click());
                ui.painter().circle_filled(
                    r.center(),
                    if response.hovered() { 8. } else { 6.5 },
                    *color,
                );
                if response.clicked() {
                    self.edit("Track color", |p| {
                        p.track_mut(id)?.color = i;
                        Ok(())
                    });
                    ui.close();
                }
            }
        });
        ui.separator();
        if menu(ui, ic::TRASH, "Delete track", "") {
            self.view.select_track(id);
            self.remove();
        }
    }
    fn ruler(&mut self, ui: &mut Ui, r: Rect, g: Grid) {
        let p = ui.painter().with_clip_rect(r);
        fill(&p, r, 0, rgb(0x1b1e24));
        let a = g.x(self.p().cycle.start);
        let b = g.x(self.p().cycle.end);
        fill(
            &p,
            box_at(a, r.top(), b - a, 19.),
            0,
            if self.flags.cycle {
                mix(PANEL, MINT, 0.09)
            } else {
                rgb(0x252932)
            },
        );
        let loop_color = if self.punch != Punch::Off {
            RED
        } else if self.flags.cycle {
            MINT
        } else {
            DIM
        };
        fill(&p, box_at(a, r.top(), b - a, 2.), 0, loop_color);
        for x in [a, b - 4.] {
            fill(&p, box_at(x, r.top(), 4., 9.), 1, loop_color);
        }
        let mut marker_hit = None;
        let pointer = ui.input(|i| i.pointer.press_origin().or_else(|| i.pointer.hover_pos()));
        for (index, m) in self.p().markers.iter().enumerate() {
            let x = g.x(m.beat);
            if x + 170. < r.left() || x > r.right() {
                continue;
            }
            let available = self
                .p()
                .markers
                .get(index + 1)
                .map_or(170., |m| (g.x(m.beat) - x).clamp(0., 170.));
            if available < 14. {
                continue;
            }
            let width =
                (26. + p.layout_no_wrap(m.name.clone(), bold(10.5), SOFT).size().x).min(available);
            let area = box_at(x + 4., r.top(), width - 4., 19.);
            let hover = pointer.is_some_and(|pt| area.contains(pt));
            if hover {
                marker_hit = Some((index, m.beat));
            }
            let col = if hover {
                TEXT
            } else if self.flags.cycle && x >= a && x < b {
                MINT
            } else {
                SOFT
            };
            filled_icon(
                &p,
                pos2(x + 14., r.top() + 10.),
                solid::FLAG_PENNANT,
                11.,
                col,
            );
            label_fit(
                &p,
                box_at(x + 24., r.top(), width - 24., 20.),
                &m.name,
                10.5,
                col,
                true,
            );
        }
        hline(&p, r.left(), r.right(), r.top() + 19., LINE);
        guides::lines(
            self.p().bars(),
            g.first,
            g.time(r.right()),
            g.ppb,
            27.,
            false,
            |line| {
                let x = g.x(line.beat);
                if line.pulse != 1 {
                    vline(&p, x, r.bottom() - 4., r.bottom(), DIM);
                    return;
                }
                let col = if line.change.is_some() {
                    MINT
                } else if (line.bar - 1) % 4 == 0 {
                    TEXT
                } else {
                    SOFT
                };
                vline(
                    &p,
                    x,
                    r.bottom() - if line.change.is_some() { 18. } else { 8. },
                    r.bottom(),
                    col,
                );
                let mut label = line.bar.to_string();
                let needed = label.len() as f32 * 7. + 8.;
                if line.room < needed {
                    return;
                }
                if let Some(m) = line.change
                    && line.room > needed + 34.
                {
                    label.push_str(&format!("  {}/{}", m.beats, m.unit));
                }
                mono(
                    &p,
                    pos2(x + 6., r.bottom() - 12.),
                    Align2::LEFT_CENTER,
                    label,
                    11.,
                    col,
                );
            },
        );
        hline(&p, r.left(), r.right(), r.bottom() - 1., LINE);
        for point in self.p().tempo_changes.points() {
            if point.beat < g.first {
                continue;
            }
            let x = g.x(point.beat);
            if x > r.right() {
                break;
            }
            fill(&p, box_at(x - 1., r.bottom() - 9., 2., 9.), 0, AMBER);
            p.circle_filled(pos2(x, r.bottom() - 8.), 2.5, AMBER);
        }
        let response = ui.interact(r, ui.id().with("ruler"), Sense::click_and_drag());
        if let Some(pos) = response.interact_pointer_pos().or(response.hover_pos()) {
            let time = self.snap_song(g.time(pos.x));
            let upper = pos.y < r.top() + 20.;
            if response.hovered() {
                self.hint = if marker_hit.is_some() {
                    "Click to jump   ·   Drag to move the marker   ·   Double-click to edit".into()
                } else if upper {
                    "Drag to set the loop   ·   Double-click to add or edit a marker".into()
                } else {
                    "Click or drag to seek   ·   Scroll to zoom".into()
                };
                ui.ctx().set_cursor_icon(if marker_hit.is_some() {
                    CursorIcon::Grab
                } else if upper {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::PointingHand
                });
            }
            if response.double_clicked() && upper {
                self.marker(marker_hit.map_or(time, |(_, b)| b));
            } else if response.clicked() {
                self.seek(marker_hit.map_or(time, |(_, b)| b));
            }
            if response.secondary_clicked() {
                self.marker(marker_hit.map_or(time, |(_, b)| b));
            }
            if response.drag_started() {
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                self.view.arrangement.drag = Some(
                    if let Some((index, original)) = marker_hit
                        && (origin.x - a).abs() > 8.
                        && (origin.x - b).abs() > 8.
                    {
                        Drag::Marker { index, original }
                    } else if origin.y < r.top() + 20. {
                        Drag::Range {
                            start: (origin.x - a).abs() < 9.,
                            end: (origin.x - b).abs() < 9.,
                            beat: self.snap_song(g.time(origin.x)),
                        }
                    } else {
                        Drag::Seek
                    },
                );
            }
            if response.dragged() {
                match self.view.arrangement.drag {
                    Some(Drag::Seek) => self.seek(time),
                    Some(Drag::Marker { index, original }) => {
                        let dx = response.total_drag_delta().unwrap_or_default().x;
                        let moved = self
                            .snap_song(original + dx as f64 / g.ppb as f64)
                            .clamp(0., MAX_BEAT);
                        self.drag("Move marker", |p| {
                            p.markers
                                .get_mut(index)
                                .context("marker no longer exists")?
                                .beat = moved;
                            p.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                            Ok(())
                        });
                    }
                    Some(Drag::Range { start, end, beat }) => {
                        let min = if self.view.snap { self.view.grid } else { 0.01 };
                        self.flags.cycle = true;
                        self.drag("Set loop", |p| {
                            if start {
                                p.cycle.start = time.min(p.cycle.end - min).max(0.);
                            } else if end {
                                p.cycle.end = time.max(p.cycle.start + min);
                            } else {
                                p.cycle = Region {
                                    start: beat.min(time),
                                    end: beat.max(time).max(beat.min(time) + min),
                                };
                            }
                            Ok(())
                        });
                    }
                    _ => (),
                }
            }
        }
        if response.drag_stopped() {
            self.view.arrangement.drag = None;
        }
    }
}
impl Studio {
    fn locate(&self, g: Grid, pos: Pos2) -> Option<(Id, Option<Id>, Edge)> {
        let idx = g.at(pos.y);
        let t = self.p().tracks.get(idx)?;
        let clip = t
            .clips
            .iter()
            .rev()
            .filter(|c| self.view.clips.contains(&c.id))
            .chain(t.clips.iter().rev())
            .find(|c| g.clip(idx, c).contains(pos));
        let mut edge = Edge::Move;
        if let Some(c) = clip {
            let r = g.clip(idx, c);
            let fade = pos.y < r.top() + 9. && r.width() > 30. && self.view.clips.contains(&c.id);
            if fade && (pos.x - r.left() - c.fade_line(0).0 as f32 * g.ppb).abs() < 9. {
                edge = Edge::FadeIn;
            } else if fade && (r.right() - pos.x - c.fade_line(1).0 as f32 * g.ppb).abs() < 9. {
                edge = Edge::FadeOut;
            } else if pos.x < r.left() + 5. {
                edge = Edge::Left;
            } else if pos.x > r.right() - 5. {
                edge = Edge::Right;
            }
        }
        Some((t.id, clip.map(|c| c.id), edge))
    }
    fn timeline_input(&mut self, ui: &mut Ui, g: Grid) {
        let response = ui.interact(g.r, ui.id().with("timeline"), Sense::click_and_drag());
        let modifiers = ui.input(|i| i.modifiers);
        let extend = modifiers.shift || modifiers.command;
        let here = response.interact_pointer_pos().or(response.hover_pos());
        if let Some(pos) = here {
            let time = self.snap_song(g.time(pos.x));
            let hit = self.locate(g, pos);
            if response.hovered() {
                let cursor = match (self.view.tool, hit) {
                    _ if matches!(self.view.automation, Some(Target::Mix(_))) => {
                        CursorIcon::Crosshair
                    }
                    (Tool::Select, Some((_, Some(_), Edge::Move))) => CursorIcon::Grab,
                    (Tool::Select, Some((_, Some(_), _))) => CursorIcon::ResizeHorizontal,
                    (Tool::Select, _) => CursorIcon::Default,
                    _ => CursorIcon::Crosshair,
                };
                ui.ctx().set_cursor_icon(cursor);
                self.hint = if matches!(self.view.automation, Some(Target::Mix(_))) {
                    "Drag to draw automation   ·   Right-click a point to remove it".into()
                } else if hit.is_some_and(|(_, clip, _)| clip.is_some()) {
                    "Drag to move   ·   Alt-drag to copy   ·   Drag edges to trim   ·   Drag top corners to fade".into()
                } else {
                    "Double-click for a clip   ·   Drag to select   ·   Alt-scroll to zoom".into()
                };
            }
            if let Some(Target::Mix(lane)) = self.view.automation {
                self.automation_input(ui, &response, g, Target::Mix(lane), pos);
                if response.drag_stopped() {
                    self.view.arrangement.drag = None;
                }
                return;
            }
            if let Some((track, clip, _)) = hit {
                if response.secondary_clicked() {
                    self.view.arrangement.last_menu = Some((track, clip, time));
                    if let Some(id) = clip {
                        if !self.view.clips.contains(&id) {
                            self.select(id);
                        }
                    } else {
                        self.view.select_track(track);
                    }
                }
                if response.clicked() {
                    if let Some(id) = clip {
                        if extend && self.view.clips.contains(&id) {
                            self.view.clips.remove(&id);
                            self.view.clip = self.view.clips.last().copied();
                        } else {
                            self.view.select_clip(self.session.project(), id, extend);
                        }
                        match self.view.tool {
                            Tool::Erase => {
                                self.select(id);
                                self.remove();
                            }
                            Tool::Split => {
                                self.select(id);
                                self.split(time);
                            }
                            _ if response.double_clicked() => self.view.pane(Pane::Editor),
                            _ => (),
                        }
                    } else {
                        self.view.select_track(track);
                        self.seek(time);
                        if response.double_clicked() || self.view.tool == Tool::Draw {
                            if self.p().track(track).is_ok_and(Track::is_bus) {
                                self.open_routing(track);
                            } else if self.p().track(track).is_ok_and(Track::is_audio) {
                                self.import_dialog();
                            } else {
                                let length = self.bar_shift(time, 1.);
                                self.new_midi(track, time, length);
                            }
                        }
                    }
                }
            }
            if response.drag_started() {
                let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                if let Some((track, clip, edge)) = self.locate(g, from) {
                    self.view.arrangement.drag = Some(if let Some(id) = clip {
                        if !self.view.clips.contains(&id) {
                            self.view.select_clip(self.session.project(), id, extend);
                        }
                        Drag::Clip {
                            clip: id,
                            edge,
                            copy: modifiers.alt,
                        }
                    } else if self.view.tool == Tool::Draw
                        && self.p().track(track).is_ok_and(|t| t.is_instrument())
                    {
                        Drag::Draw {
                            track,
                            beat: self.snap_song(g.time(from.x)),
                            id: None,
                        }
                    } else {
                        Drag::Box { from }
                    });
                }
            }
            if response.dragged() || response.drag_stopped() {
                let dx = response.total_drag_delta().unwrap_or_default().x as f64 / g.ppb as f64;
                let dy = response.total_drag_delta().unwrap_or_default().y / g.row;
                match self.view.arrangement.drag {
                    Some(Drag::Clip { clip, edge, copy }) if response.dragged() => {
                        let ids = self.view.clips.clone();
                        let min = if self.view.snap {
                            self.view.grid.min(0.25)
                        } else {
                            0.01
                        };
                        let delta = self.view.snap(dx);
                        let snap_bars = self.view.snap && self.view.bar_grid;
                        let mut new_ids = vec![];
                        self.drag("Edit clips", |p| {
                            let delta = if snap_bars
                                && matches!(edge, Edge::Move | Edge::Left | Edge::Right)
                            {
                                let original = p.clip(clip)?;
                                let anchor = if edge == Edge::Right {
                                    original.end()
                                } else {
                                    original.beat
                                };
                                p.bars().snap(anchor + dx) - anchor
                            } else {
                                delta
                            };
                            let (timeline, c) = p.timed_clip(clip)?;
                            let (a, b) = (c.beat, c.end());
                            match edge {
                                Edge::Left => {
                                    c.trim((a + delta).clamp(0., (b - min).max(0.)), b, timeline)?
                                }
                                Edge::Right => c.trim(a, (b + delta).max(a + min), timeline)?,
                                Edge::FadeIn => p.clip_mut(clip)?.set_fade(0, g.time(pos.x) - a),
                                Edge::FadeOut => p.clip_mut(clip)?.set_fade(1, b - g.time(pos.x)),
                                Edge::Move => {
                                    let earliest = ids
                                        .iter()
                                        .filter_map(|id| p.clip(*id).ok())
                                        .map(|c| c.beat)
                                        .fold(a, f64::min);
                                    let delta = delta.max(-earliest);
                                    let mut moves = vec![];
                                    for id in ids {
                                        let src = p.owner(id)?;
                                        let at = p
                                            .tracks
                                            .iter()
                                            .position(|t| t.id == src)
                                            .context("unknown track")?;
                                        let dst = (at as isize + dy.round() as isize)
                                            .clamp(0, p.tracks.len() as isize - 1)
                                            as usize;
                                        let dest = if !p.tracks[dst].is_bus()
                                            && p.tracks[at].is_audio() == p.tracks[dst].is_audio()
                                        {
                                            p.tracks[dst].id
                                        } else {
                                            src
                                        };
                                        moves.push((id, dest, p.clip(id)?.beat + delta));
                                    }
                                    for (id, to, beat) in moves {
                                        new_ids.push(p.move_clip(id, to, beat, copy)?);
                                    }
                                }
                            }
                            Ok(())
                        });
                        if copy && !new_ids.is_empty() {
                            ui.data_mut(|d| d.insert_temp(response.id.with("copies"), new_ids));
                        }
                    }
                    Some(Drag::Clip { copy: true, .. }) if response.drag_stopped() => {
                        if let Some(ids) =
                            ui.data_mut(|d| d.remove_temp::<Vec<Id>>(response.id.with("copies")))
                            && !ids.is_empty()
                        {
                            self.select(ids[0]);
                            self.view.clips = ids.into_iter().collect();
                        }
                    }
                    Some(Drag::Box { from }) => {
                        let range = Rect::from_two_pos(from, pos);
                        let p = ui.painter().with_clip_rect(g.r);
                        fill(&p, range, 2, tint(MINT, 28));
                        border(&p, range, 2, MINT);
                        let mut selected = BTreeSet::new();
                        for (i, t) in self.p().tracks.iter().enumerate() {
                            for c in &t.clips {
                                if g.clip(i, c).intersects(range) {
                                    selected.insert(c.id);
                                }
                            }
                        }
                        if let Some(&first) = selected.first() {
                            self.select(first);
                            self.view.clips = selected;
                        } else {
                            self.view.select_track(self.view.track);
                        }
                    }
                    Some(Drag::Draw { track, beat, id }) => {
                        if response.dragged() {
                            let mut created = id;
                            self.drag("Draw MIDI clip", |p| {
                                let id = p.id();
                                let t = p.track_mut(track)?;
                                t.clips.push(Clip::midi(
                                    id,
                                    t.name.clone(),
                                    beat.min(time),
                                    (time - beat).abs().max(0.125),
                                    vec![],
                                ));
                                created = Some(id);
                                Ok(())
                            });
                            self.view.arrangement.drag = Some(Drag::Draw {
                                track,
                                beat,
                                id: created,
                            });
                        } else if let Some(id) = id {
                            self.select(id);
                            self.view.pane(Pane::Editor);
                        }
                    }
                    _ => (),
                }
            }
        }
        if response.drag_stopped() {
            self.view.arrangement.drag = None;
        }
        response.context_menu(|ui| {
            ui.set_min_width(198.);
            if let Some((track, clip, time)) = self.view.arrangement.last_menu {
                if let Some(id) = clip {
                    if menu(ui, ic::PENCIL_SIMPLE, "Rename clip", "") {
                        self.rename(Name::Clip(id));
                    }
                    if menu(ui, ic::SCISSORS, "Split here", "") {
                        self.split(time);
                    }
                    if self.p().clip(id).is_ok_and(|c| !c.is_midi())
                        && menu(ui, ic::WAVEFORM, "Time & pitch…", "")
                    {
                        self.show_stretch(id);
                    }
                    if self.p().clip(id).is_ok_and(|c| !c.is_midi()) {
                        if menu(ui, ic::VINYL_RECORD, "Create sampler", "") {
                            self.instrument_from_clip(id, false);
                        }
                        if menu(ui, ic::GRID_FOUR, "Slice to drum kit", "") {
                            self.instrument_from_clip(id, true);
                        }
                    }
                    if menu(ui, ic::UNITE, "Consolidate clips", "⌘ J") {
                        self.consolidate_clips();
                    }
                    if self.view.clips.len() > 1
                        && self.p().track(track).is_ok_and(Track::is_audio)
                        && menu(ui, ic::WAVE_SINE, "Crossfade…", "⌘ F")
                    {
                        self.join_dialog(self.view.clips.iter().copied().collect());
                    }
                    if menu(ui, ic::REPEAT, "Loop selection", "⌘ L") {
                        self.cycle_selection();
                    }
                    if menu(ui, ic::SPEAKER_SLASH, "Toggle clip mute", "") {
                        self.edit("Mute clip", |p| {
                            let c = p.clip_mut(id)?;
                            c.muted = !c.muted;
                            Ok(())
                        });
                    }
                    ui.separator();
                    if menu(ui, ic::COPY, "Duplicate", "⌘ D") {
                        self.paste(true);
                    }
                    if menu(ui, ic::COPY_SIMPLE, "Copy", "⌘ C") {
                        self.copy(false);
                    }
                    if menu(ui, ic::TRASH, "Delete", "Del") {
                        self.remove();
                    }
                } else if self.p().track(track).is_ok_and(|t| t.is_instrument())
                    && menu(ui, ic::MUSIC_NOTES_PLUS, "Create MIDI clip", "")
                {
                    self.new_midi(track, time, self.bar_shift(time, 1.));
                }
                if self.clipboard.is_some() && menu(ui, ic::CLIPBOARD, "Paste here", "⌘ V") {
                    self.seek(time);
                    self.paste(false);
                }
                if menu(ui, ic::FLAG_PENNANT, "Set marker", "") {
                    self.marker(time);
                }
                if menu(ui, ic::FILE_AUDIO, "Import here…", "") {
                    self.seek(time);
                    self.import_dialog();
                }
            }
        });
    }
    fn draw_curve(
        &self,
        p: &Painter,
        g: Grid,
        index: usize,
        target: Target,
        track: Id,
        color: Color32,
    ) {
        let Ok(points) = target.points(self.p(), track) else {
            return;
        };
        let boundary = |time| {
            g.point(
                index,
                target,
                time,
                target.value(self.p(), track, time).unwrap_or_default(),
            )
        };
        let end = g.time(g.r.right());
        let first = points.partition_point(|pt| pt.beat < g.first);
        let last = points.partition_point(|pt| pt.beat <= end);
        let mut line = Vec::with_capacity(last - first + 2);
        line.push(boundary(g.first));
        for pt in &points[first..last] {
            let pos = g.point(index, target, pt.beat, pt.value);
            line.push(pos);
            p.circle_filled(pos, 4., color);
            p.circle_stroke(pos, 4., Stroke::new(1.3, BG));
        }
        line.push(boundary(end));
        p.line(line, Stroke::new(1.6, color));
    }
    fn insert_curve(&mut self, ui: &mut Ui, g: Grid) {
        let Some(
            target @ Target::Insert {
                track,
                effect,
                control,
            },
        ) = self.view.automation
        else {
            return;
        };
        let Ok(fx) = self.p().effect(track, effect) else {
            return;
        };
        let label = fx.control_label(control).unwrap_or("Control").to_owned();
        let channel = self.p().track(track).ok();
        let color = channel.map_or(MINT, |t| CATALOG[t.color]);
        let name = format!(
            "{}  ·  {}",
            channel.map_or("Master", |t| &t.name),
            fx.name()
        );
        let p = ui.painter().clone();
        let head = box_at(
            g.r.left() - self.header_width,
            g.r.top(),
            self.header_width,
            g.row,
        );
        fill(&p, head, 0, mix(PANEL, color, 0.07));
        let body = p.with_clip_rect(g.r);
        fill(&body, g.r, 0, mix(BG, color, 0.04));
        self.grid(&body, g);
        let y = head.center().y;
        label_fit(
            &p,
            box_at(head.left() + 14., y - 24., head.width() - 54., 22.),
            &name,
            11.5,
            SOFT,
            false,
        );
        label_fit(
            &p,
            box_at(head.left() + 14., y + 1., head.width() - 133., 22.),
            &label,
            12.5,
            color,
            true,
        );
        let value = target
            .value(self.p(), track, self.beat())
            .unwrap_or_default();
        mono(
            &p,
            pos2(head.right() - 50., y + 12.),
            Align2::RIGHT_CENTER,
            match control {
                ControlId::Knob(knob) => {
                    super::devices::parameter_text(fx.kind, knob as usize, value)
                }
                ControlId::Plugin(_) => format!("{:.1}%", value * 100.),
            },
            11.,
            TEXT,
        );
        if btn(
            ui,
            center(head.right() - 22., y - 13., 25., 24.),
            ic::X,
            "Hide insert automation",
            false,
        )
        .clicked()
        {
            self.view.automation = None;
        }
        if btn(
            ui,
            center(head.right() - 22., y + 13., 25., 24.),
            ic::TRASH,
            "Clear this parameter’s automation",
            false,
        )
        .clicked()
        {
            self.clear_curve(track, target);
        }
        hline(&p, head.left(), g.r.right(), g.r.bottom() - 1., LINE);
        self.draw_curve(&body, g, 0, target, track, color);
        let response = ui
            .interact(
                g.r,
                ui.id().with(("insert automation", track, effect)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::Crosshair);
        if let Some(pos) = response.interact_pointer_pos().or(response.hover_pos()) {
            self.hint = format!(
                "{}  ·  Click to add a point   ·   Drag to adjust   ·   Right-click to remove",
                label
            );
            self.automation_input(ui, &response, g, target, pos);
        }
        if response.drag_stopped() {
            self.view.arrangement.drag = None;
        }
    }
    fn automation_input(&mut self, ui: &Ui, response: &Response, g: Grid, lane: Target, pos: Pos2) {
        if response.drag_started() || response.clicked() || response.secondary_clicked() {
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let (idx, track) = match lane {
                Target::Mix(_) => {
                    let idx = g.at(from.y);
                    let Some(t) = self.p().tracks.get(idx) else {
                        return;
                    };
                    (idx, t.id)
                }
                Target::Insert { track, .. } => (0, track),
            };
            let Ok(points) = lane.points(self.p(), track) else {
                return;
            };
            let index = points
                .iter()
                .position(|pt| g.point(idx, lane, pt.beat, pt.value).distance(from) < 9.);
            if response.secondary_clicked() {
                if let Some(index) = index {
                    self.edit("Remove automation point", |p| {
                        lane.points_mut(p, track)?.remove(index);
                        Ok(())
                    });
                }
                return;
            }
            self.view.arrangement.drag = Some(Drag::Point { track, index });
        }
        if (response.dragged() || response.clicked())
            && let Some(Drag::Point { track, index }) = self.view.arrangement.drag
        {
            let idx = match lane {
                Target::Mix(_) => {
                    let Some(idx) = self.p().tracks.iter().position(|t| t.id == track) else {
                        return;
                    };
                    idx
                }
                Target::Insert { .. } => 0,
            };
            let value = g.value(idx, lane, pos.y);
            self.put_point(track, lane, self.snap_song(g.time(pos.x)), value, index);
            self.hint = format!("{}   {value:.2}", lane.label());
        }
    }
}

fn draw_notes(
    data: &Painter,
    body: Rect,
    notes: impl Iterator<Item = Note> + Clone,
    offset: f64,
    ppb: f32,
    color: Color32,
) {
    let lo = notes.clone().map(|n| n.key).min().unwrap_or(48) as f32;
    let hi = notes.clone().map(|n| n.key).max().unwrap_or(72) as f32;
    let range = (hi - lo).max(8.);
    let h = (body.height() / (range + 1.)).clamp(1.75, 3.);
    for n in notes {
        let x = body.left() + (n.beat - offset) as f32 * ppb;
        let y =
            body.center().y + ((hi + lo) / 2. - n.key as f32) * (body.height() - h - 2.) / range;
        let w = (n.length as f32 * ppb - 0.8).max(1.5);
        if x + w >= body.left() && x < body.right() {
            fill(data, box_at(x, y - h / 2., w, h), 1, color);
        }
    }
}

pub(super) fn render_clip(
    p: &Painter,
    r: Rect,
    project: &Project,
    clip: &Clip,
    c: Color32,
    selected: bool,
    hover: bool,
) {
    let edge = if selected {
        mix(c, TEXT, 0.27)
    } else if hover {
        c
    } else {
        mix(BG, c, 0.67)
    };
    let face = mix(
        BG,
        c,
        if selected {
            0.39
        } else if hover {
            0.32
        } else {
            0.245
        },
    );
    fill(p, r, 5, face);
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let title = box_at(r.left(), r.top(), r.width(), 16.);
    p.rect_filled(
        title,
        CornerRadius {
            nw: 5,
            ne: 5,
            sw: 0,
            se: 0,
        },
        if selected { c } else { mix(BG, c, 0.42) },
    );
    let fg = if selected { INK } else { mix(c, TEXT, 0.49) };
    let mut inset = 7.;
    if clip.muted {
        icon(
            &p,
            pos2(title.left() + 13., title.center().y),
            ic::SPEAKER_SLASH,
            12.,
            fg,
        );
        inset = 22.;
    }
    label_fit(
        &p,
        box_at(
            title.left() + inset,
            title.top(),
            title.width() - inset - 6.,
            16.,
        ),
        &clip.name,
        10.6,
        fg,
        true,
    );
    let body = Rect::from_min_max(
        pos2(r.left() + 2., title.bottom() + 2.),
        r.right_bottom() - vec2(2., 2.),
    );
    if body.is_positive() {
        let notes = clip.notes();
        let data = p.with_clip_rect(body.intersect(p.clip_rect()));
        if !clip.is_midi() {
            waveform(&data, body, clip, project, c);
        } else if !notes.is_empty() {
            let ppb = body.width() / clip.length as f32;
            let color = mix(c, TEXT, if selected { 0.22 } else { 0.05 });
            draw_notes(
                &data,
                body,
                notes.iter().copied(),
                clip.offset(),
                ppb,
                color,
            );
        }
        for i in 0..2 {
            let (fade, _, _) = clip.fade_line(i);
            if fade == 0. && !selected && !hover {
                continue;
            }
            let amount = (fade / clip.length) as f32 * r.width();
            let x = if i == 0 {
                r.left() + amount
            } else {
                r.right() - amount
            };
            if amount > 0. {
                crossfade::draw_fade(
                    &p,
                    clip,
                    i,
                    Rect::from_min_max(pos2(r.left(), title.bottom()), r.right_bottom()),
                    1.1,
                    90,
                );
            }
            if selected && hover {
                p.circle_filled(
                    pos2(
                        x.clamp(r.left() + 2., r.right().max(r.left() + 4.) - 2.),
                        r.top() + 4.,
                    ),
                    3.,
                    TEXT,
                );
            }
        }
    }
    border(&p, r, 5, edge);
    if selected {
        for x in [r.left() + 2., r.right() - 2.] {
            fill(&p, center(x, r.center().y + 4., 2., 11.), 1, TEXT);
        }
    }
}
pub(super) fn waveform(p: &Painter, r: Rect, c: &Clip, project: &Project, color: Color32) {
    let Content::Audio {
        asset, channels, ..
    } = c.content
    else {
        return;
    };
    let Some(s) = project.assets.get(&asset) else {
        return;
    };
    let visible = r.intersect(p.clip_rect());
    let timeline = project.timeline();
    let first = c.audio_time(0., timeline);
    let slope = (c.audio_time(c.length, timeline) - first) / timeline.duration(c.beat, c.end());
    let step = c.length / r.width().max(1.) as f64;
    let source = |x: i32| {
        first + slope * timeline.duration(c.beat, c.beat + (x as f32 - r.left()) as f64 * step)
    };
    let cy = r.center().y;
    let amp = (0.62 * crate::ui::dsp::db(c.gain_db)).min(4.);
    hline(p, visible.left(), visible.right(), cy, tint(color, 110));
    for x in visible.left().floor() as i32..visible.right().ceil() as i32 {
        let [lo, hi] = s.peak_for(source(x), source(x + 1), channels);
        let top = cy - r.height() * (hi * amp).min(0.49);
        let bottom = cy - r.height() * (lo * amp).max(-0.49);
        if bottom - top > 0.1 {
            vline(p, x as f32, top, bottom.max(top + 0.65), color);
        }
    }
}
