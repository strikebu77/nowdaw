//! Bus assignment is available from the arrangement, channel strip and rack.
use super::*;

impl Studio {
    pub(super) fn group_tracks(&mut self, track: Id) {
        let mut ids: BTreeSet<_> = self
            .view
            .clips
            .iter()
            .filter_map(|&id| self.p().owner(id).ok())
            .collect();
        if !ids.contains(&track) {
            ids = BTreeSet::from([track]);
        }
        if track == 0 || self.view.master {
            self.notify("Select a track or clips to group");
            return;
        }
        let count = self.p().tracks.iter().filter(|t| t.is_bus()).count();
        let name = format!("Bus {}", count + 1);
        if let Some(id) = self.command(
            "Group tracks",
            Edit::Group {
                tracks: ids.into_iter().collect(),
                name,
            },
        ) {
            self.open_routing(id);
        }
    }
    pub(super) fn open_routing(&mut self, id: Id) {
        self.view.select_track(id);
        self.view.fx_index = 0;
        self.view.arrangement.scroll_to = id;
        self.view.pane(Pane::Editor);
    }
    pub(super) fn output_menu(&mut self, ui: &mut Ui, track: Id) {
        let Ok(source) = self.p().track(track) else {
            return;
        };
        let output = source.output;
        let mut choices = vec![(0, "Master".to_owned())];
        choices.extend(
            self.p()
                .tracks
                .iter()
                .filter(|t| t.is_bus() && self.p().can_route(track, t.id))
                .map(|t| (t.id, t.name.clone())),
        );
        ScrollArea::vertical()
            .id_salt(("outputs", track))
            .max_height(240.)
            .show(ui, |ui| {
                for (id, name) in choices {
                    let icon = if output == id {
                        ic::CHECK
                    } else if id == 0 {
                        ic::SPEAKER_HIGH
                    } else {
                        ic::STACK
                    };
                    if menu(ui, icon, &name.chars().take(24).collect::<String>(), "")
                        && output != id
                    {
                        self.command("Change output", Edit::Route { track, output: id });
                    }
                }
            });
        ui.separator();
        if menu(ui, ic::PLUS, "Group on new bus", "⌘ G") {
            self.view.master = false;
            self.group_tracks(track);
        }
    }
    pub(super) fn output_button(&mut self, ui: &mut Ui, r: Rect, track: Id) {
        let Ok(source) = self.p().track(track) else {
            return;
        };
        let bus = self.p().track(source.output).ok();
        let name = bus.map_or("Master", |t| &t.name);
        let color = bus.map_or(SOFT, |t| CATALOG[t.color]);
        let response = hit(ui, r, ("output", track), &format!("Route output · {name}"));
        let p = ui.painter();
        fill(
            p,
            r,
            5,
            if response.hovered() {
                HOVER
            } else {
                mix(PANEL, color, 0.10)
            },
        );
        icon(
            p,
            pos2(r.left() + 11., r.center().y),
            ic::ARROW_BEND_DOWN_RIGHT,
            12.,
            color,
        );
        label_fit(
            p,
            box_at(r.left() + 20., r.top(), r.width() - 37., r.height()),
            name,
            11.5,
            color,
            true,
        );
        icon(
            p,
            pos2(r.right() - 10., r.center().y),
            ic::CARET_DOWN,
            10.,
            color,
        );
        popup(&response, 217., |ui| self.output_menu(ui, track));
    }

    pub(super) fn bus_panel(&mut self, ui: &mut Ui, r: Rect, bus: Id) {
        let Ok(track) = self.p().track(bus) else {
            return;
        };
        let parent = track.output;
        let color = CATALOG[track.color];
        let count = self.p().tracks.iter().filter(|t| t.output == bus).count();
        let p = ui.painter().clone();
        fill(&p, r, 0, rgb(0x171a20));
        let x = r.left() + 20.;
        let y = r.top() + 25.;
        icon(&p, pos2(x + 10., y), ic::STACK, 22., color);
        label_fit(
            &p,
            box_at(x + 29., y - 14., r.width() - 332., 28.),
            &format!(
                "{}  ·  {} input{}",
                track.name,
                count,
                if count == 1 { "" } else { "s" }
            ),
            15.,
            TEXT,
            true,
        );
        text(
            &p,
            pos2(r.right() - 197., y),
            Align2::RIGHT_CENTER,
            "Output",
            12.,
            SUB,
        );
        self.output_button(ui, box_at(r.right() - 186., y - 13., 166., 26.), bus);
        text(
            &p,
            pos2(x, y + 30.),
            Align2::LEFT_CENTER,
            "Click a track to route it here. Click again to send it to the bus output.",
            12.,
            SOFT,
        );
        let body = box_at(x, r.top() + 78., r.width() - 40., r.height() - 87.);
        if !body.is_positive() {
            return;
        }
        let columns = (body.width() / 214.).floor().max(1.) as usize;
        let width = (body.width() - 8.) / columns as f32;
        let choices: Vec<_> = self
            .p()
            .tracks
            .iter()
            .filter(|t| self.p().can_route(t.id, bus))
            .map(|t| {
                (
                    t.id,
                    t.name.clone(),
                    t.output == bus,
                    t.instrument.voice,
                    CATALOG[t.color],
                    self.p()
                        .track(t.output)
                        .map_or("Master", |p| &p.name)
                        .to_owned(),
                )
            })
            .collect();
        if choices.is_empty() {
            text(
                &p,
                body.center(),
                Align2::CENTER_CENTER,
                "Add an audio or instrument track to start routing.",
                13.,
                SUB,
            );
            return;
        }
        let mut change = None;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            ScrollArea::vertical()
                .id_salt(("bus", bus))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_height(choices.len().div_ceil(columns) as f32 * 55.);
                    let origin = ui.min_rect().min;
                    let p = ui.painter().clone();
                    for (n, (id, name, active, voice, c, output)) in choices.iter().enumerate() {
                        let tile = box_at(
                            origin.x + (n % columns) as f32 * width,
                            origin.y + (n / columns) as f32 * 55.,
                            width - 9.,
                            47.,
                        );
                        if !ui.is_rect_visible(tile) {
                            continue;
                        }
                        let action = hit(
                            ui,
                            tile,
                            ("input", bus, *id),
                            if *active {
                                "Send to the bus output"
                            } else {
                                "Route to this bus"
                            },
                        );
                        fill(
                            &p,
                            tile,
                            7,
                            if action.hovered() {
                                HOVER
                            } else if *active {
                                mix(BAR, *c, 0.14)
                            } else {
                                BAR
                            },
                        );
                        let y = tile.center().y;
                        let x = tile.left();
                        icon(&p, pos2(x + 22., y), voice_icon(*voice), 19., *c);
                        label_fit(
                            &p,
                            box_at(x + 42., y - 19., tile.width() - 78., 21.),
                            name,
                            12.5,
                            TEXT,
                            true,
                        );
                        label_fit(
                            &p,
                            box_at(x + 42., y + 1., tile.width() - 78., 18.),
                            output,
                            11.,
                            if *active { *c } else { SUB },
                            false,
                        );
                        icon(
                            &p,
                            pos2(tile.right() - 20., y),
                            if *active {
                                ic::CHECK_CIRCLE
                            } else {
                                ic::PLUS_CIRCLE
                            },
                            18.,
                            if *active { MINT } else { SUB },
                        );
                        if action.clicked() {
                            change = Some((*id, if *active { parent } else { bus }));
                        }
                    }
                });
        });
        if let Some((track, output)) = change {
            self.command("Route bus input", Edit::Route { track, output });
        }
    }
}
