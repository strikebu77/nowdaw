//! Search commands, devices and arrangement objects from the same field.
use super::*;
use dialogs::Name;

#[derive(Clone, Copy)]
enum Action {
    Import,
    Media,
    Export,
    Project,
    Setup,
    Tempo,
    Signature,
    Section(SectionAction),
    Help,
    Save,
    Undo,
    Redo,
    Add(Voice),
    Insert(FxKind),
    Panel(Pane),
    Master,
    Group,
    Loop,
    Split,
    Consolidate,
    Blend,
    Stretch(Id),
    SampleClip(Id, bool),
    ClipSettings(Id),
    MidiTools,
    Quantize,
    AddClip,
    Bounce(Id),
    Rename(Name),
    ToggleLane(Lane),
    Jump(f64),
    Track(Id),
    Clip(Id),
    Effect(Id, usize),
    Marker,
    Fit,
    ToggleMono,
    #[cfg(not(target_arch = "wasm32"))]
    Plugin,
}

struct Row {
    action: Action,
    title: String,
    detail: String,
    glyph: &'static str,
    color: Color32,
    score: u8,
}
#[derive(Default)]
pub(super) struct Find {
    query: String,
    rows: Vec<Row>,
    selected: usize,
    offset: f32,
    revision: Option<u64>,
}

impl Studio {
    pub(super) fn find_dialog(&mut self, ui: &mut Ui, find: &mut Find) -> bool {
        const HEIGHT: f32 = 39.;
        let width = 524.;
        let height = (ui.ctx().content_rect().height() - 190.).clamp(HEIGHT * 3., HEIGHT * 9.);
        ui.set_width(width);
        let (up, down, enter, escape) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if escape {
            return true;
        }
        let (header, _) = ui.allocate_exact_size(vec2(width, 34.), Sense::hover());
        icon(
            ui.painter(),
            header.left_center() + vec2(12., 0.),
            ic::MAGNIFYING_GLASS,
            21.,
            MINT,
        );
        let edit = ui.put(
            box_at(header.left() + 32., header.top() + 3., width - 85., 29.),
            TextEdit::singleline(&mut find.query)
                .id_salt("quick search")
                .font(FontId::proportional(16.))
                .frame(false)
                .char_limit(130)
                .hint_text("Search commands, tracks, clips or markers…"),
        );
        edit.request_focus();
        let close = btn(
            ui,
            center(header.right() - 16., header.center().y, 30., 29.),
            ic::X,
            "Close search · Esc",
            false,
        );
        if close.clicked() {
            return true;
        }
        if edit.changed() || find.revision != Some(self.session.revision()) {
            find.rows = self.results(&find.query);
            find.revision = Some(self.session.revision());
            find.offset = 0.;
            find.selected = 0;
        }
        let count = find.rows.len();
        if (up || down) && count > 0 {
            find.selected = if up {
                (find.selected + count - 1) % count
            } else {
                (find.selected + 1) % count
            };
            let top = find.selected as f32 * HEIGHT;
            find.offset = find.offset.clamp((top + HEIGHT - height).max(0.), top);
        }
        let mut action = None;
        ui.separator();
        if count == 0 {
            let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            strong(
                ui.painter(),
                r.center() - vec2(0., 11.),
                Align2::CENTER_CENTER,
                "No matches",
                15.,
                TEXT,
            );
            text(
                ui.painter(),
                r.center() + vec2(0., 14.),
                Align2::CENTER_CENTER,
                "Try a track name, a tool or an effect.",
                12.5,
                SUB,
            );
        } else {
            ui.spacing_mut().item_spacing.y = 0.;
            let area = ScrollArea::vertical()
                .id_salt("search results")
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .vertical_scroll_offset(find.offset)
                .show_rows(ui, HEIGHT, count, |ui, range| {
                    for index in range {
                        let row = &find.rows[index];
                        let (r, response) =
                            ui.allocate_exact_size(vec2(width - 12., HEIGHT), Sense::click());
                        let p = ui.painter();
                        let selected = find.selected == index;
                        if selected || response.hovered() {
                            fill(
                                p,
                                r.shrink2(vec2(0., 1.5)),
                                6,
                                if selected {
                                    mix(BAR, MINT, 0.12)
                                } else {
                                    HOVER
                                },
                            );
                        }
                        icon(
                            p,
                            r.left_center() + vec2(19., 0.),
                            row.glyph,
                            18.,
                            if selected { MINT } else { row.color },
                        );
                        label_fit(
                            p,
                            box_at(r.left() + 40., r.top(), 282., HEIGHT),
                            &row.title,
                            13.2,
                            TEXT,
                            selected,
                        );
                        let detail = if ui.ctx().os() == egui::os::OperatingSystem::Mac {
                            row.detail.clone()
                        } else {
                            row.detail.replace("⌘ ", "Ctrl ").replace("⇧ ", "Shift ")
                        };
                        let g = p.layout_no_wrap(
                            detail,
                            FontId::proportional(11.5),
                            if selected { MINT } else { SUB },
                        );
                        let w = g.size().x.min(166.);
                        let d = box_at(r.right() - 13. - w, r.top(), w, HEIGHT);
                        p.with_clip_rect(d).galley(
                            pos2(d.right() - g.size().x, d.center().y - g.size().y * 0.5),
                            g,
                            SUB,
                        );
                        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            action = Some(row.action);
                        }
                    }
                });
            find.offset = area.state.offset.y.max(0.);
            ui.spacing_mut().item_spacing.y = 9.;
            if enter {
                action = Some(find.rows[find.selected].action);
            }
        }
        ui.separator();
        let (footer, _) = ui.allocate_exact_size(vec2(width, 18.), Sense::hover());
        text(
            ui.painter(),
            footer.left_center(),
            Align2::LEFT_CENTER,
            "↑ ↓   Navigate       Enter   Open       Esc   Close",
            11.5,
            SUB,
        );
        text(
            ui.painter(),
            footer.right_center(),
            Align2::RIGHT_CENTER,
            format!("{count} {}", if count == 1 { "result" } else { "results" }),
            11.5,
            SUB,
        );
        if let Some(action) = action {
            edit.surrender_focus();
            self.perform(action);
            return true;
        }
        false
    }

    pub(super) fn find(&mut self) {
        if self.locked() {
            self.notify("Stop recording before opening search");
            return;
        }
        self.dialog = Some(Dialog::Find(Find::default()));
    }

    fn results(&self, query: &str) -> Vec<Row> {
        use Action::*;
        let query = query.trim().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut rows = vec![];
        let mut add = |action, title: &str, detail: &str, tags: &str, glyph, color| {
            let score = if terms.is_empty() {
                0
            } else {
                let name = title.to_lowercase();
                if name == query {
                    0
                } else if name.starts_with(&query) {
                    1
                } else if terms.iter().all(|word| name.contains(word)) {
                    2
                } else {
                    let haystack = format!("{name} {detail} {tags}").to_lowercase();
                    if !terms.iter().all(|word| haystack.contains(word)) {
                        return;
                    }
                    3
                }
            };
            rows.push(Row {
                action,
                title: title.to_owned(),
                detail: detail.to_owned(),
                glyph,
                color,
                score,
            });
        };
        let mut command = |action, title: &str, key: &str, tags: &str, glyph| {
            add(action, title, key, tags, glyph, SOFT)
        };
        command(
            Media,
            "Project Media",
            "⌘ B",
            "samples files preview listen library browser",
            ic::WAVEFORM,
        );
        command(
            Import,
            "Import audio or MIDI",
            "⌘ I",
            "files wav mp3 sampler",
            ic::FILE_AUDIO,
        );
        command(
            Tempo,
            "Tempo map",
            "⇧ ⌘ M",
            "change bpm timing",
            ic::WAVE_SINE,
        );
        command(
            Signature,
            "Time signatures",
            "",
            "meter change pickup bars",
            ic::METRONOME,
        );
        command(
            Section(SectionAction::Repeat),
            "Repeat section",
            "⇧ ⌘ D",
            "duplicate time range loop",
            ic::REPEAT,
        );
        command(
            Section(SectionAction::Insert),
            "Insert silence",
            "",
            "space time range section loop",
            ic::PLUS,
        );
        command(
            Section(SectionAction::Delete),
            "Delete time",
            "",
            "remove section loop range",
            ic::TRASH,
        );
        command(
            Panel(Pane::Mixer),
            "Mixer",
            "M",
            "volume mute solo sends pan levels",
            ic::FADERS,
        );
        command(
            Panel(Pane::Devices),
            "Devices",
            "V",
            "plugins rack instrument effects input",
            ic::PLUG,
        );
        command(
            MidiTools,
            "MIDI tools",
            "T",
            "key scale humanize legato transpose notes velocity",
            ic::MUSIC_NOTES,
        );
        command(
            Setup,
            "Audio & MIDI settings",
            "⌘ ,",
            "preferences devices microphone input monitoring latency buffer controller",
            ic::GEAR_SIX,
        );
        command(
            Export,
            "Export mix, stems or MIDI",
            "⇧ ⌘ E",
            "render wav loudness levels analyze lufs",
            ic::EXPORT,
        );
        command(
            Panel(Pane::Editor),
            "Clip editor",
            "E",
            "piano roll audio drum grid",
            ic::PENCIL_SIMPLE,
        );
        command(
            Project,
            "Project settings",
            "",
            "meter signature key tempo loop",
            ic::METRONOME,
        );
        command(
            Marker,
            "Add marker at playhead",
            "",
            "flag section",
            ic::FLAG_PENNANT,
        );
        command(
            Master,
            "Master inserts",
            "",
            "effect device chain limiter",
            ic::SPEAKER_HIGH,
        );
        command(
            ToggleMono,
            "Toggle mono monitoring",
            "⇧ M",
            "listen speakers",
            ic::HEADPHONES,
        );
        command(
            Fit,
            "Fit arrangement",
            "",
            "zoom out timeline",
            ic::ARROWS_OUT_LINE_HORIZONTAL,
        );
        command(
            Save,
            "Save project",
            "⌘ S",
            "file download",
            ic::FLOPPY_DISK,
        );
        command(
            Rename(Name::Project),
            "Rename project",
            "",
            "title",
            ic::PENCIL_SIMPLE,
        );
        command(Help, "Keyboard shortcuts", "F1", "help keys", ic::KEYBOARD);
        if self.session.undo_label().is_some() {
            command(Undo, "Undo", "⌘ Z", "history", ic::ARROW_COUNTER_CLOCKWISE)
        }
        if self.session.redo_label().is_some() {
            command(Redo, "Redo", "⇧ ⌘ Z", "history", ic::ARROW_CLOCKWISE)
        }
        #[cfg(not(target_arch = "wasm32"))]
        command(
            Plugin,
            "Load CLAP or VST3 plugin",
            "",
            "add instrument effect device external library",
            ic::PLUG,
        );
        if let Ok(t) = self.p().track(self.view.track)
            && !self.view.master
        {
            command(
                Group,
                "Group selected tracks",
                "⌘ G",
                "route bus",
                ic::STACK,
            );
            command(
                Bounce(t.id),
                "Bounce track in place",
                "",
                "freeze print render",
                ic::WAVEFORM,
            );
            command(
                Rename(Name::Track(t.id)),
                "Rename track",
                "",
                "name",
                ic::PENCIL_SIMPLE,
            );
            if t.is_instrument() {
                command(
                    AddClip,
                    "New MIDI clip at playhead",
                    "",
                    "draw add region",
                    ic::MUSIC_NOTES,
                )
            }
            if !t.takes.is_empty() {
                command(
                    Panel(Pane::Takes),
                    "Take lanes",
                    "",
                    "comp recording passes",
                    ic::STACK,
                )
            }
        }
        if let Some(c) = self.selected() {
            command(
                ClipSettings(c.id),
                "Clip settings",
                "",
                "fades reverse gain quantize speed",
                ic::GEAR_SIX,
            );
            command(Split, "Split at playhead", "⌘ E", "cut clip", ic::SCISSORS);
            command(Loop, "Loop selection", "⌘ L", "cycle range", ic::REPEAT);
            command(
                Rename(Name::Clip(c.id)),
                "Rename clip",
                "",
                "name",
                ic::PENCIL_SIMPLE,
            );
            if c.is_midi() {
                command(
                    Quantize,
                    "Quantize notes",
                    "Q",
                    "snap timing grid",
                    ic::MAGNET,
                );
            } else {
                command(
                    Stretch(c.id),
                    "Time & pitch",
                    "",
                    "stretch duration semitones audio warp",
                    ic::WAVEFORM,
                );
                command(
                    SampleClip(c.id, false),
                    "Create sampler from clip",
                    "",
                    "sample keyboard audio",
                    ic::VINYL_RECORD,
                );
                command(
                    SampleClip(c.id, true),
                    "Slice to drum kit",
                    "",
                    "slices pads sample loop",
                    ic::GRID_FOUR,
                );
                command(
                    Blend,
                    "Crossfade adjoining clips",
                    "⌘ F",
                    "blend cuts audio",
                    ic::WAVE_SINE,
                );
            }
        }
        if self.view.clips.len() > 1 {
            command(
                Consolidate,
                "Consolidate clips",
                "⌘ J",
                "join selection",
                ic::STACK,
            );
        }
        for voice in Voice::ALL {
            let key = match voice {
                Voice::Audio => "⌘ T",
                Voice::Keys => "⇧ ⌘ T",
                _ => "",
            };
            add(
                Add(voice),
                &format!("Add {} track", voice.label()),
                key,
                "new instrument channel",
                voice_icon(voice),
                MINT,
            );
        }
        for fx in FxKind::BUILTINS {
            let tag = match fx {
                FxKind::Equalizer => "equalizer eq",
                FxKind::Compressor => "sidechain duck",
                _ => "",
            };
            add(
                Insert(fx),
                &format!("Add {}", fx.label()),
                "Insert",
                &format!("effect device fx {tag}"),
                ic::WAVE_SINE,
                MINT,
            );
        }
        for lane in Lane::ALL {
            add(
                ToggleLane(lane),
                &format!("Show {} automation", lane.label()),
                "Lane",
                "envelope draw curve",
                ic::FADERS,
                SOFT,
            );
        }
        let bar = |beat: f64| format!("Bar {}", self.p().bars().position(beat).0);
        for marker in &self.p().markers {
            add(
                Jump(marker.beat),
                &marker.name,
                &format!("Marker  ·  {}", bar(marker.beat)),
                "go jump section",
                ic::FLAG_PENNANT,
                AMBER,
            );
        }
        for track in &self.p().tracks {
            let color = CATALOG[track.color];
            add(
                Track(track.id),
                &track.name,
                "Track",
                track.instrument.voice.label(),
                voice_icon(track.instrument.voice),
                color,
            );
            if !terms.is_empty() {
                for c in &track.clips {
                    let kind = if c.is_midi() {
                        "midi clip"
                    } else {
                        "audio clip"
                    };
                    add(
                        Clip(c.id),
                        &c.name,
                        &format!("{}  ·  {}", track.name, bar(c.beat)),
                        kind,
                        if c.is_midi() {
                            ic::MUSIC_NOTES
                        } else {
                            ic::WAVEFORM
                        },
                        color,
                    );
                }
            }
        }
        for (track, name, fx) in self
            .p()
            .tracks
            .iter()
            .map(|t| (t.id, t.name.as_str(), &t.effects))
            .chain([(0, "Master", &self.p().master_fx)])
        {
            for (index, e) in fx.iter().enumerate() {
                let title = e
                    .external
                    .as_ref()
                    .map_or_else(|| e.kind.label(), |e| e.name.as_str());
                add(
                    Effect(track, index + 1),
                    title,
                    name,
                    "effect device insert fx",
                    ic::PLUG,
                    MINT,
                );
            }
        }
        rows.sort_by_key(|r| r.score);
        rows
    }

    fn perform(&mut self, action: Action) {
        use Action::*;
        match action {
            Media => self.show_media(),
            Import => self.import_dialog(),
            Export => self.show_export(),
            Setup => self.settings(),
            Project => self.project_settings(),
            Help => self.dialog = Some(Dialog::Help),
            Tempo => self.tempo_map(),
            Signature => self.meter_map(),
            Section(action) => self.section(action),
            Save => self.save(false),
            Undo => self.undo(false),
            Redo => self.undo(true),
            Rename(which) => self.rename(which),
            Panel(pane) => self.view.pane(pane),
            Master => {
                self.view.master = true;
                self.view.fx_index = 0;
                self.view.pane(Pane::Devices);
            }
            Add(voice) => self.new_track(voice),
            AddClip => {
                self.midi_at_cursor(self.view.track, 1.);
            }
            MidiTools => self.midi_tools(),
            Quantize => self.quantize(),
            Group => self.group_tracks(self.view.track),
            Loop => self.cycle_selection(),
            Split => self.split(self.beat()),
            Consolidate => self.consolidate_clips(),
            Blend => self.join_dialog(self.view.clips.iter().copied().collect()),
            Stretch(id) => self.show_stretch(id),
            SampleClip(id, kit) => self.instrument_from_clip(id, kit),
            ClipSettings(id) => self.clip_settings(id),
            Bounce(id) => self.dialog = Some(Dialog::BounceTrack(id, 2.)),
            ToggleLane(lane) => self.view.automation = Some(Target::Mix(lane)),
            ToggleMono => self.toggle_mono(),
            Fit => self.fit_arrangement(),
            Marker => self.marker(self.snap_song(self.beat()).max(0.)),
            Jump(beat) => {
                self.seek(beat);
                self.view.arrangement.start = (beat - self.view.arrangement.span * 0.15).max(0.);
            }
            Track(id) => {
                self.view.select_track(id);
                self.view.arrangement.scroll_to = id;
            }
            Clip(id) => {
                self.select(id);
                self.view.arrangement.scroll_to = self.view.track;
                if let Some(clip) = self.selected() {
                    let beat = clip.beat;
                    let end = clip.end();
                    let v = &mut self.view.arrangement;
                    if beat < v.start || end > v.start + v.span {
                        v.start = (beat - v.span * 0.1).max(0.);
                    }
                }
                self.view.pane(Pane::Editor);
            }
            Insert(kind) => {
                self.view.pane(Pane::Devices);
                self.add_insert(if self.view.master { 0 } else { self.view.track }, kind);
            }
            Effect(track, index) => {
                if track == 0 {
                    self.view.master = true
                } else {
                    self.view.select_track(track);
                    self.view.arrangement.scroll_to = track;
                }
                self.view.fx_index = index;
                self.view.pane(Pane::Devices);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Plugin => {
                self.view.pane(Pane::Devices);
                self.dialog = Some(Dialog::Plugin);
            }
        }
    }
}
