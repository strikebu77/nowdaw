//! Shared audio sources. Reuse an existing recording without duplicating PCM.
use super::*;

#[derive(Default)]
pub(super) struct Media {
    find: String,
    selected: Option<Id>,
}

impl Studio {
    pub(super) fn show_media(&mut self) {
        if self.locked() {
            self.notify("Stop recording before opening Project Media");
            return;
        }
        let selected = self.selected().and_then(|c| match c.content {
            Content::Audio { asset, .. } => Some(asset),
            _ => None,
        });
        self.dialog = Some(Dialog::Media(Media {
            selected,
            ..Default::default()
        }));
    }
    pub(super) fn place_media(&mut self, asset: Id, sampler: bool) {
        let at = self.snap_song(self.beat()).max(0.);
        let track = self.view.track;
        if sampler {
            let target = self.edit("Use as sampler", |p| {
                let name = p
                    .assets
                    .get(&asset)
                    .context("sample not found")?
                    .name
                    .clone();
                let id = if p.track(track).is_ok_and(|t| {
                    t.instrument.voice == Voice::Sampler
                        && !t.effects.iter().any(|fx| fx.is_instrument() && fx.enabled)
                }) {
                    track
                } else {
                    p.add_track(name, Voice::Sampler)
                };
                p.map_sample(id, None, Some(asset), None)?;
                Ok(id)
            });
            if let Some(id) = target {
                self.view.select_track(id);
                self.view.fx_index = 0;
                self.view.arrangement.scroll_to = id;
                self.view.pane(Pane::Devices);
                self.notify("Sample loaded · Play with the keys in Devices");
            }
        } else {
            let id = self.edit("Insert audio", |p| {
                let id = if p.track(track).is_ok_and(Track::is_audio) {
                    track
                } else {
                    let name = p
                        .assets
                        .get(&asset)
                        .context("sample not found")?
                        .name
                        .clone();
                    p.add_track(name, Voice::Audio)
                };
                p.add_audio(id, at, asset)
            });
            if let Some(id) = id {
                self.select(id);
                self.view.pane(Pane::Editor);
                self.view.arrangement.scroll_to = self.view.track;
                self.notify("Audio placed at the playhead");
            }
        }
    }
    /// Keep pending cut/paste recordings available until the clipboard changes.
    fn removable_media(&self, usage: &std::collections::BTreeMap<Id, usize>) -> BTreeSet<Id> {
        let mut unused: BTreeSet<_> = self
            .p()
            .assets
            .keys()
            .copied()
            .filter(|id| !usage.contains_key(id))
            .collect();
        if let Some(Clipboard::Clips(items)) = &self.clipboard {
            for (_, c) in items {
                if let Content::Audio { asset, .. } = c.content {
                    unused.remove(&asset);
                }
            }
        }
        unused
    }
    pub(super) fn media_dialog(&mut self, ui: &mut Ui, state: &mut Media) -> bool {
        let mut done = false;
        ui.set_width(560.);
        let usage = self.p().asset_usage();
        let unused = self.removable_media(&usage);
        let assets = &self.p().assets;
        let size = assets.values().map(|s| s.frames.len()).sum::<usize>() as f64 * 8. / 1048576.;
        ui.horizontal(|ui| {
            ui.heading("Project Media");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                done = ui.button("Close").clicked();
                ui.label(
                    RichText::new(format!("{} sources    ·    {size:.1} MiB", assets.len()))
                        .color(SUB)
                        .size(12.),
                );
            });
        });
        ui.add(
            TextEdit::singleline(&mut state.find)
                .hint_text("Search recordings and samples")
                .desired_width(f32::INFINITY)
                .char_limit(180),
        );
        let query = state.find.trim().to_lowercase();
        let rows: Vec<_> = assets
            .iter()
            .filter(|(_, s)| s.name.to_lowercase().contains(&query))
            .collect();
        if !rows.iter().any(|(id, _)| Some(**id) == state.selected) {
            state.selected = rows.first().map(|(id, _)| **id);
        }
        let preview = self.audio.client.audition();
        let mut cue = None;
        let mut insert = false;
        let mut sampler = false;
        let height = (ui.ctx().content_rect().height() - 270.).clamp(112., 280.);
        UiFrame::NONE
            .fill(BG)
            .corner_radius(6)
            .inner_margin(5)
            .show(ui, |ui| {
                ui.set_min_size(vec2(550., height));
                if rows.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(if assets.is_empty() {
                                "Import audio or record a take to see it here"
                            } else {
                                "No matching sources"
                            })
                            .color(SUB),
                        )
                    });
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false; 2])
                        .max_height(height)
                        .show_rows(ui, 47., rows.len(), |ui, range| {
                            for &(&id, sample) in &rows[range] {
                                let (r, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 47.),
                                    Sense::hover(),
                                );
                                let play = box_at(r.left() + 3., r.top() + 5., 37., 37.);
                                let response = ui
                                    .interact(
                                        Rect::from_min_max(pos2(play.right(), r.top()), r.max),
                                        ui.id().with(("sample", id)),
                                        Sense::click(),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                let button = hit(ui, play, ("listen", id), "Preview source");
                                let selected = state.selected == Some(id);
                                let p = ui.painter();
                                if selected || response.hovered() || button.hovered() {
                                    fill(
                                        p,
                                        r,
                                        5,
                                        if selected {
                                            mix(BAR, MINT, 0.12)
                                        } else {
                                            PANEL
                                        },
                                    );
                                }
                                let playing = preview.is_some_and(|(key, _)| key == id);
                                let color = if playing || selected || button.hovered() {
                                    MINT
                                } else {
                                    SOFT
                                };
                                icon(
                                    p,
                                    play.center(),
                                    if playing { ic::STOP } else { ic::PLAY },
                                    18.,
                                    color,
                                );
                                let x = play.right() + 5.;
                                label_fit(
                                    p,
                                    box_at(x, r.top() + 3., r.width() - 235., 21.),
                                    &sample.name,
                                    13.,
                                    if selected { MINT } else { TEXT },
                                    true,
                                );
                                let count = usage.get(&id).copied().unwrap_or_default();
                                let used = match count {
                                    0 => "Unused".to_string(),
                                    1 => "1 use".to_string(),
                                    n => format!("{n} uses"),
                                };
                                text(
                                    p,
                                    pos2(x, r.top() + 33.),
                                    Align2::LEFT_CENTER,
                                    format!(
                                        "{:.2} s    ·    {} kHz    ·    {used}",
                                        sample.seconds(),
                                        sample.rate as f64 / 1000.
                                    ),
                                    11.,
                                    SUB,
                                );
                                let wave = box_at(r.right() - 177., r.top() + 5., 164., 37.);
                                let clip = Clip::audio(
                                    0,
                                    String::new(),
                                    0.,
                                    self.p().timeline().beat(sample.seconds()),
                                    id,
                                );
                                arrange::waveform(
                                    p,
                                    wave,
                                    &clip,
                                    self.p(),
                                    if selected { MINT } else { SUB },
                                );
                                if let Some((_, seconds)) = preview.filter(|(key, _)| *key == id) {
                                    let at = wave.left()
                                        + wave.width() * (seconds / sample.seconds()) as f32;
                                    vline(p, at, wave.top(), wave.bottom(), TEXT);
                                }
                                if button.clicked() {
                                    state.selected = Some(id);
                                    cue = Some((!playing).then_some(id));
                                }
                                if response.clicked() || response.double_clicked() {
                                    state.selected = Some(id);
                                    insert = response.double_clicked();
                                }
                            }
                        });
                }
            });
        if let Some(asset) = cue {
            self.audio.resume();
            let result = self.audio.client.preview_asset(asset);
            self.check(result);
        }
        ui.label(RichText::new("Preview with ▶   ·   Double-click to insert   ·   Reusing a source shares its audio").color(SUB).size(12.));
        ui.horizontal(|ui| {
            if ui.button("Import…").clicked() {
                self.import_dialog();
                done = true;
            }
            if ui
                .add_enabled(
                    !unused.is_empty(),
                    Button::new(format!("Remove unused ({})", unused.len())),
                )
                .on_hover_text("Remove unused audio from this project. Undo restores it.")
                .clicked()
            {
                self.edit("Remove unused media", |p| {
                    p.assets.retain(|id, _| !unused.contains(id));
                    Ok(())
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                insert |= ui
                    .add_enabled(
                        state.selected.is_some(),
                        Button::new(RichText::new("Insert at playhead").color(INK).strong())
                            .fill(MINT),
                    )
                    .clicked();
                sampler = ui
                    .add_enabled(state.selected.is_some(), Button::new("Use as sampler"))
                    .on_hover_text("Use the selected sampler or create a new sampler track")
                    .clicked();
            });
        });
        if (insert || sampler)
            && let Some(id) = state.selected
        {
            self.place_media(id, sampler);
            done = true;
        }
        done
    }
}
