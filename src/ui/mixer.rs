use super::*;
use nowdaw_engine::dsp::to_db;

pub(super) struct Touch {
    track: Id,
    lane: Target,
    points: Vec<Point>,
}

impl Studio {
    /// Read mode trims an existing envelope as a unit. Touch mode replaces
    /// only the swept interval, preserving points on either side.
    pub(super) fn mix_change(&mut self, track: Id, lane: Lane, value: f32) {
        self.control_change(track, Target::Mix(lane), value);
    }
    pub(super) fn control_change(&mut self, track: Id, lane: Target, value: f32) {
        if self.locked() {
            return;
        }
        let beat = self.beat().clamp(0., MAX_BEAT);
        let [lo, hi] = lane.range();
        let writing = self.view.automation.is_some() && self.view.touch_write;
        if writing {
            self.view.automation = Some(lane);
            if self.touch.as_ref().is_some_and(|s| {
                s.track != track
                    || s.lane != lane
                    || s.points.last().is_some_and(|p| p.beat > beat + MIN_BEAT)
            }) {
                self.touch = None;
                self.session.finish();
            }
            let touch = self.touch.get_or_insert_with(|| Touch {
                track,
                lane,
                points: vec![],
            });
            let now = Point {
                beat,
                value: value.clamp(lo, hi),
            };
            if let Some(last) = touch.points.last_mut()
                && (last.beat - beat).abs() < MIN_BEAT
            {
                last.value = now.value;
            } else {
                touch.points.push(now);
                let n = touch.points.len();
                if n > 2
                    && touch.points[n - 2].value == now.value
                    && touch.points[n - 3].value == now.value
                {
                    touch.points.remove(n - 2);
                }
            }
            let points = touch.points.clone();
            self.drag("Write automation", |p| {
                let first = points[0].beat;
                let last = points[points.len() - 1].beat;
                let entry = (first - 1. / 32.).max(0.);
                let initial = lane.value(p, track, entry)?.clamp(lo, hi);
                let envelope = lane.points_mut(p, track)?;
                if first > MIN_BEAT
                    && envelope
                        .iter()
                        .all(|p| p.beat < entry - MIN_BEAT || p.beat >= first)
                {
                    envelope.push(Point {
                        beat: entry,
                        value: initial,
                    });
                }
                envelope.retain(|p| p.beat < first - MIN_BEAT || p.beat > last + MIN_BEAT);
                envelope.extend(points);
                envelope.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                Ok(())
            });
        } else {
            let label = match lane {
                Target::Mix(_) => "Mix level",
                Target::Insert { .. } => "Insert parameter",
            };
            self.drag(label, |p| {
                let diff = value - lane.value(p, track, beat)?;
                if !lane.points(p, track)?.is_empty() {
                    for point in lane.points_mut(p, track)? {
                        point.value = (point.value + diff).clamp(lo, hi);
                    }
                }
                lane.set(p, track, value)
            });
        }
    }
    pub(super) fn mixer(&mut self, ui: &mut Ui, r: Rect) {
        let size = 116.;
        let master = box_at(r.right() - 137., r.top(), 137., r.height());
        let tracks = Rect::from_min_max(r.left_top(), master.left_bottom());
        ui.scope_builder(UiBuilder::new().max_rect(tracks), |ui| {
            ui.set_clip_rect(tracks);
            ScrollArea::horizontal()
                .id_salt("mixer scrolling")
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: false,
                    ..egui::scroll_area::ScrollSource::ALL
                })
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    let n = self.p().tracks.len();
                    let (area, _) = ui.allocate_exact_size(
                        vec2(
                            (n as f32 * size + 106.).max(tracks.width()),
                            r.height() - 8.,
                        ),
                        Sense::hover(),
                    );
                    let p = ui.painter().clone();
                    fill(&p, area, 0, BG);
                    let reveal = self.view.reveal_mixer.take();
                    for i in 0..n {
                        let channel = box_at(
                            area.left() + size * i as f32,
                            area.top(),
                            size,
                            area.height(),
                        );
                        if Some(self.p().tracks[i].id) == reveal {
                            ui.scroll_to_rect(channel, None);
                        }
                        if channel.intersects(ui.clip_rect()) {
                            self.channel(ui, channel, Some(i));
                        }
                    }
                    let add = btn(
                        ui,
                        center(
                            area.left() + n as f32 * size + 49.,
                            area.center().y,
                            34.,
                            34.,
                        ),
                        ic::PLUS,
                        "Add track",
                        false,
                    );
                    border(&p, add.rect, 5, RULE);
                    popup(&add, 208., |ui| self.add_menu(ui));
                });
        });
        self.channel(ui, master, None);
    }
    fn channel(&mut self, ui: &mut Ui, r: Rect, index: Option<usize>) {
        let p = ui.painter().clone();
        let t = index.and_then(|i| self.p().tracks.get(i));
        let id = t.map_or(0, |t| t.id);
        let master = index.is_none();
        let bus = t.is_some_and(Track::is_bus);
        let beat = self.beat();
        let level = t.map_or(self.p().master_db, |t| t.value(Lane::Volume, beat));
        let automated = t.is_some_and(|t| !t.automation[Lane::Volume as usize].is_empty());
        let color = t.map_or(MINT, |t| CATALOG[t.color]);
        let name = t.map_or("Master", |t| &t.name);
        let selected = if master {
            self.view.master
        } else {
            !self.view.master && id == self.view.track
        };
        let bg = if master {
            BAR
        } else if selected {
            mix(PANEL, color, 0.076)
        } else {
            PANEL
        };
        let sends = t.map(|t| {
            (
                [t.value(Lane::Reverb, beat), t.value(Lane::Delay, beat)],
                t.value(Lane::Pan, beat),
                [t.mute, t.solo, t.armed],
            )
        });
        let inserts = self.p().fx(id).map_or(0, |fx| fx.len());
        let peaks = self.peaks[index.unwrap_or(MAX_TRACKS)];
        let x = r.left();
        let y = r.top();
        let mid = r.center().x;
        fill(&p, r, 0, bg);
        fill(&p, box_at(x, y, r.width() - 1., 2.5), 0, color);
        vline(&p, r.right() - 1., y, r.bottom(), LINE);
        let title = box_at(x + 4., y + 4., r.width() - 8., 23.);
        let select = hit(
            ui,
            title,
            ("channel", id),
            "Select track · Double-click for devices",
        );
        label_fit(
            &p,
            title.shrink2(vec2(7., 0.)),
            name,
            12.,
            if select.hovered() || selected {
                color
            } else {
                TEXT
            },
            true,
        );
        if !master {
            select.context_menu(|ui| self.track_menu(ui, id));
        }
        if select.clicked() || select.double_clicked() {
            if master {
                self.view.master = true;
            } else {
                self.view.select_track(id);
            }
            self.view.fx_index = 0;
            if select.double_clicked() {
                self.view.pane(Pane::Devices);
            }
        }
        let compact = r.height() < 205.;
        let controls_y = y + if compact { 45. } else { 55. };
        if let Some((send, pan, switches)) = sends {
            for (i, (label, value)) in [("Rev", send[0]), ("Pan", 0.5 + pan / 2.), ("Dly", send[1])]
                .into_iter()
                .enumerate()
            {
                let origin = pos2(mid + (i as f32 - 1.) * 33., controls_y);
                let dial_response = ui
                    .interact(
                        center(origin.x, origin.y, 30., 30.),
                        ui.id().with(("channel control", id, i)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(CursorIcon::ResizeVertical)
                    .on_hover_text(if i == 1 {
                        fmt_pan(pan)
                    } else {
                        format!("{label} send   {:.0}%", value * 100.)
                    });
                dial(
                    &p,
                    origin,
                    if compact { 9. } else { 11. },
                    value,
                    if dial_response.hovered() { TEXT } else { color },
                    i == 1,
                );
                if !compact {
                    text(
                        &p,
                        origin - vec2(0., 19.),
                        Align2::CENTER_CENTER,
                        label,
                        9.5,
                        SUB,
                    );
                }
                if dial_response.dragged() || dial_response.double_clicked() {
                    let v = if dial_response.double_clicked() {
                        if i == 1 { 0.5 } else { 0. }
                    } else {
                        (value
                            + (dial_response.drag_delta().x - dial_response.drag_delta().y) / 112.)
                            .clamp(0., 1.)
                    };
                    self.mix_change(
                        id,
                        [Lane::Reverb, Lane::Pan, Lane::Delay][i],
                        if i == 1 { v * 2. - 1. } else { v },
                    );
                }
            }
            for i in 0..3 {
                let b = center(mid + (i as f32 - 1.) * 31., r.bottom() - 17., 26., 20.);
                if i == 2 && bus {
                    if btn(ui, b, ic::STACK, "Manage bus inputs", false).clicked() {
                        self.open_routing(id);
                    }
                    continue;
                }
                let resp = hit(
                    ui,
                    b,
                    (id, i, "mixer switch"),
                    ["Mute", "Solo", "Record arm"][i],
                );
                let active = switches[i];
                fill(
                    &p,
                    b,
                    4,
                    if active {
                        [AMBER, MINT, RED][i]
                    } else if resp.hovered() {
                        HOVER
                    } else {
                        RAISED
                    },
                );
                if i == 2 {
                    p.circle_filled(b.center(), 4., if active { INK } else { RED });
                } else {
                    strong(
                        &p,
                        b.center(),
                        Align2::CENTER_CENTER,
                        if i == 0 { "M" } else { "S" },
                        10.5,
                        if active { INK } else { SOFT },
                    );
                }
                if resp.clicked() {
                    self.toggle_channel(id, i);
                }
            }
        } else {
            icon(&p, pos2(mid - 34., controls_y), ic::SPEAKER_HIGH, 20., MINT);
            text(
                &p,
                pos2(mid + 7., controls_y),
                Align2::CENTER_CENTER,
                "Stereo",
                12.,
                SOFT,
            );
            let peak = to_db(peaks[0].max(peaks[1]));
            mono(
                &p,
                pos2(mid, r.bottom() - 17.),
                Align2::CENTER_CENTER,
                format!("Peak  {}", fmt_db(peak)),
                11.,
                if peak > 0. { RED } else { SUB },
            );
        }
        let top = controls_y + 17.;
        let fx = box_at(x + 12., top, r.width() - 24., 19.);
        let response = hit(ui, fx, ("insert button", id), "Open instrument and effects");
        fill(
            &p,
            fx,
            4,
            if response.hovered() {
                HOVER
            } else {
                mix(bg, TEXT, 0.06)
            },
        );
        text(
            &p,
            fx.center(),
            Align2::CENTER_CENTER,
            format!("{} FX   ›", inserts),
            11.,
            if inserts == 0 { SUB } else { SOFT },
        );
        if response.clicked() {
            if !master {
                self.view.select_track(id);
            }
            self.view.master = master;
            self.view.fx_index = 0;
            self.view.pane(Pane::Devices);
        }
        let show_route = r.height() >= 222. && self.p().tracks.iter().any(Track::is_bus);
        if show_route && !master {
            self.output_button(ui, box_at(fx.left(), fx.bottom() + 4., fx.width(), 20.), id);
        }
        let start = top + if show_route { 53. } else { 29. };
        let end = (r.bottom() - 55.).max(start + 10.);
        let fader = box_at(mid - 37., start - 4., 39., end - start + 8.);
        let gain = ui
            .interact(fader, ui.id().with(("fader", id)), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeVertical)
            .on_hover_text(if automated {
                "Automated volume · Drag to trim or enable Touch to write"
            } else {
                "Drag to adjust · Double-click for unity"
            });
        let scale = |v: f32| end - (end - start) * ((v + 72.) / 84.).clamp(0., 1.).powf(1.9);
        let x = mid - 21.;
        fill(&p, box_at(x - 2., start, 4., end - start), 2, LINE);
        fill(
            &p,
            box_at(x - 1., scale(level), 2., end - scale(level)),
            1,
            color,
        );
        for db in [-48., -24., -12., -6., 0., 6.] {
            let y = scale(db);
            hline(&p, x + 5., x + 12., y, if db == 0. { SOFT } else { RULE });
        }
        let f = center(x, scale(level), 24., 11.);
        fill(
            &p,
            f,
            3,
            if gain.hovered() {
                TEXT
            } else if automated {
                MINT
            } else {
                SOFT
            },
        );
        hline(&p, f.left() + 2., f.right() - 2., f.center().y, BG);
        meter(&p, box_at(mid + 3., start, 15., end - start), peaks, true);
        if end - start > 66. {
            for (v, s) in [(0., "0"), (0.35, "12"), (0.68, "30"), (1., "54")] {
                mono(
                    &p,
                    pos2(mid + 23., start + v * (end - start)),
                    Align2::LEFT_CENTER,
                    s,
                    9.5,
                    DIM,
                );
            }
        }
        if gain.is_pointer_button_down_on() || gain.double_clicked() {
            let v = if gain.double_clicked() {
                0.
            } else {
                let f = gain
                    .interact_pointer_pos()
                    .map_or(0., |pt| ((end - pt.y) / (end - start)).clamp(0., 1.));
                if f < 0.008 {
                    -90.
                } else {
                    84. * f.powf(1. / 1.9) - 72.
                }
            };
            if master {
                self.drag("Move master fader", |p| {
                    p.master_db = v;
                    Ok(())
                });
            } else {
                self.mix_change(id, Lane::Volume, v);
            }
        }
        mono(
            &p,
            pos2(mid, r.bottom() - 40.),
            Align2::CENTER_CENTER,
            fmt_db(level),
            11.5,
            TEXT,
        );
    }
}
