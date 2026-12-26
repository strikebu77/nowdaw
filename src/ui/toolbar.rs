use super::*;
use dialogs::{Dialog, Name};
const GRIDS: [(&str, f64); 8] = [
    ("1 bar", 0.),
    ("1/2", 2.),
    ("1/4", 1.),
    ("1/8", 0.5),
    ("1/8 T", 1. / 3.),
    ("1/16", 0.25),
    ("1/16 T", 1. / 6.),
    ("1/32", 0.125),
];

impl Studio {
    pub(super) fn header(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        fill(&p, r, 0, PANEL);
        hline(&p, r.left(), r.right(), r.bottom() - 1., LINE);
        let y = r.center().y;
        let w = r.width();
        let wide = w >= 1150.;
        let compact = w < 1000.;
        let left = r.left();
        for (i, h) in [9., 21., 30., 17., 23.].into_iter().enumerate() {
            let x = left + 20. + i as f32 * 5.2;
            let y = y + if i == 0 {
                3.
            } else if i == 4 {
                -2.
            } else {
                0.
            };
            p.line_segment(
                [pos2(x, y - h * 0.5), pos2(x, y + h * 0.5)],
                Stroke::new(3.35, MINT),
            );
            for dy in [-h * 0.5, h * 0.5] {
                p.circle_filled(pos2(x, y + dy), 1.675, MINT);
            }
        }
        let name_x = if !compact {
            strong(
                &p,
                pos2(left + 51., y),
                Align2::LEFT_CENTER,
                "NowDAW",
                17.5,
                TEXT,
            );
            vline(&p, left + 147., y - 13., y + 13., RULE);
            left + 159.
        } else {
            left + 52.
        };
        let block_width = if compact { 420. } else { 493. };
        let x =
            (r.center().x - block_width * 0.5 + if compact { 0. } else { 13. }).max(name_x + 91.);
        let title = box_at(
            name_x,
            y - 17.,
            (x - name_x - if wide { 60. } else { 12. }).clamp(60., 188.),
            34.,
        );
        let project = hit(ui, title, "project menu", "Project menu");
        if project.hovered() {
            fill(&p, title, 6, RAISED);
        }
        let label = self.p().name.as_str();
        label_fit(
            &p,
            box_at(title.left() + 7., title.top(), title.width() - 33., 34.),
            label,
            13.2,
            TEXT,
            true,
        );
        let text_w = p
            .layout_no_wrap(label.to_string(), bold(13.2), TEXT)
            .size()
            .x;
        let arrow = (title.left() + text_w + 22.).min(title.right() - 11.);
        icon(&p, pos2(arrow, y), ic::CARET_DOWN, 13., SUB);
        if self.session.dirty() {
            p.circle_filled(pos2(arrow - 8., y - 8.), 2.5, MINT);
        }
        popup(&project, 235., |ui| self.project_menu(ui));
        if wide
            && btn(
                ui,
                center(title.right() + 20., y, 31., 32.),
                ic::FLOPPY_DISK,
                "Save project · Cmd/Ctrl S",
                false,
            )
            .clicked()
        {
            self.save(false);
        }
        let step = if compact { 34. } else { 39. };
        if btn(
            ui,
            center(x + 13., y, 30., 32.),
            ic::SKIP_BACK,
            "Return to start · Home",
            false,
        )
        .clicked()
        {
            self.stop(true);
        }
        let stop = hit(
            ui,
            center(x + 13. + step, y, 32., 32.),
            "stop",
            "Stop · Enter",
        );
        fill(
            &p,
            center(stop.rect.center().x, y, 13., 13.),
            2,
            if stop.hovered() { TEXT } else { SOFT },
        );
        if stop.clicked() {
            self.stop(false);
        }
        let play = hit(
            ui,
            center(x + 14. + step * 2.08, y, 38., 38.),
            "play",
            "Play or pause · Space",
        );
        let bg = if play.hovered() {
            mix(MINT, TEXT, 0.2)
        } else {
            MINT
        };
        p.circle_filled(play.rect.center(), 18., bg);
        if self.playing() {
            filled_icon(&p, play.rect.center(), solid::PAUSE, 18., INK);
        } else {
            filled_icon(&p, play.rect.center() + vec2(1., 0.), solid::PLAY, 18., INK);
        }
        if play.clicked() {
            self.play();
        }
        let rec = hit(
            ui,
            center(x + 15. + step * 3.23, y, 32., 32.),
            "record",
            match self.punch {
                Punch::Off => "Record · R    Right-click for punch settings",
                Punch::Layer => "Record within loop · Layer a take",
                Punch::Replace => "Record within loop · Replace the recorded section",
                Punch::Takes => "Record repeated passes in the loop · Stop to choose takes",
            },
        );
        if self.locked() || rec.hovered() {
            p.circle_filled(rec.rect.center(), 15., mix(BAR, RED, 0.23));
        }
        p.circle_filled(rec.rect.center(), 7.4, RED);
        if self.locked() {
            p.circle_stroke(rec.rect.center(), 12., Stroke::new(1.3, RED));
        }
        if self.punch != Punch::Off {
            strong(
                &p,
                rec.rect.center_top() - vec2(0., 2.),
                Align2::CENTER_CENTER,
                match self.punch {
                    Punch::Replace => "REPLACE",
                    Punch::Takes => "TAKES",
                    _ => "PUNCH",
                },
                9.,
                RED,
            );
        }
        if rec.clicked() {
            self.record();
        }
        rec.context_menu(|ui| {
            ui.set_min_width(218.);
            ui.label(RichText::new("Record mode").strong());
            ui.add_enabled_ui(!self.locked(), |ui| {
                for (value, label) in [
                    (Punch::Off, "From playhead"),
                    (Punch::Layer, "Punch in loop · Layer"),
                    (Punch::Replace, "Punch in loop · Replace"),
                    (Punch::Takes, "Loop takes · Keep each pass"),
                ] {
                    if ui.selectable_value(&mut self.punch, value, label).clicked() {
                        ui.close();
                    }
                }
            });
            ui.separator();
            ui.label(
                RichText::new(
                    "Punch stops at the loop end. Loop takes records repeated passes until Stop.",
                )
                .size(11.5)
                .color(SUB),
            );
        });
        let lx = x + 16. + 4.26 * step;
        let cycle = btn(
            ui,
            center(lx, y, 31., 31.),
            ic::REPEAT,
            "Loop · L    Right-click to repeat, insert or delete time",
            self.flags.cycle,
        );
        if cycle.clicked() {
            self.flags.cycle = !self.flags.cycle;
        }
        if cycle.secondary_clicked() {
            self.section(SectionAction::Repeat);
        }
        let metronome = btn(
            ui,
            center(lx + step * 0.92, y, 31., 31.),
            ic::METRONOME,
            "Metronome · C    Right-click for count-in",
            self.flags.click,
        );
        if metronome.clicked() {
            self.flags.click = !self.flags.click;
        }
        metronome.context_menu(|ui| {
            let count = ui.checkbox(&mut self.count_in, "One-bar count-in");
            let quantize = ui.checkbox(&mut self.quantize_record, "Quantize recorded notes");
            if count.changed() || quantize.changed() {
                self.save_preferences();
            }
        });
        let time_x = lx + step + if compact { 21. } else { 29. };
        let width = if compact { 202. } else { 239. };
        let clock = box_at(time_x, y - 20., width, 40.);
        fill(&p, clock, 7, BG);
        border(&p, clock, 7, EDGE);
        let beat = self.beat();
        let (bar, pulse, tick) = self.p().bars().position(beat);
        let time = self.p().timeline().seconds(beat.max(0.));
        let current_bpm = self.p().timeline().bpm(beat);
        let a = if compact { 89. } else { 110. };
        let b = if compact { 62. } else { 71. };
        let counter = if beat < 0. {
            format!("−{:.1}", -beat)
        } else {
            format!("{bar:02}.{pulse:02}.{tick:03}")
        };
        mono(
            &p,
            pos2(time_x + a * 0.5, y - 7.),
            Align2::CENTER_CENTER,
            counter,
            if compact { 14. } else { 16. },
            if self.locked() { RED } else { TEXT },
        );
        mono(
            &p,
            pos2(time_x + a * 0.5, y + 9.),
            Align2::CENTER_CENTER,
            format!("{:02}:{:06.3}", time as u32 / 60, time % 60.),
            10.5,
            SUB,
        );
        if hit(ui, box_at(time_x, y - 19., a, 38.), "go to", "Go to a bar").clicked() {
            self.dialog = Some(Dialog::Position(bar as f64));
        }
        for dx in [a, a + b] {
            vline(&p, time_x + dx, y - 12., y + 12., EDGE);
        }
        let tempo = box_at(time_x + a, y - 20., b, 40.);
        let response = ui
            .interact(tempo, ui.id().with("tempo"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeVertical)
            .on_hover_text("Drag to adjust the current tempo · Right-click for tempo map");
        strong(
            &p,
            pos2(tempo.center().x, y - 6.),
            Align2::CENTER_CENTER,
            format!("{current_bpm:.1}"),
            14.,
            if response.hovered() { MINT } else { TEXT },
        );
        text(
            &p,
            pos2(tempo.center().x, y + 9.),
            Align2::CENTER_CENTER,
            if self.p().tempo_changes.is_empty() {
                "BPM"
            } else {
                "BPM  •"
            },
            9.5,
            if self.p().tempo_changes.is_empty() {
                SUB
            } else {
                MINT
            },
        );
        if response.dragged() {
            let bpm = (current_bpm - response.drag_delta().y as f64 * 0.5).clamp(20., 400.);
            self.drag("Change tempo", |p| {
                let mut points = p.tempo_changes.points().collect::<Vec<_>>();
                if let Some(point) = points.iter_mut().rev().find(|t| t.beat <= beat) {
                    point.bpm = bpm;
                    p.set_tempo(p.bpm, points.try_into()?)
                } else {
                    p.set_bpm(bpm)
                }
            });
        }
        if response.secondary_clicked() {
            self.tempo_map();
        }
        let m = self.p().bars().at(beat).meter;
        let signature = box_at(time_x + a + b, y - 19., width - a - b, 38.);
        let response2 = hit(
            ui,
            signature,
            "signature",
            "Time signature · Right-click to edit changes",
        );
        strong(
            &p,
            signature.center(),
            Align2::CENTER_CENTER,
            format!("{}/{}", m.beats, m.unit),
            14.,
            if response2.hovered() { MINT } else { TEXT },
        );
        if response2.secondary_clicked()
            || (response2.clicked() && !self.p().meter_changes.is_empty())
        {
            self.meter_map();
        } else if response.clicked() || response2.clicked() {
            self.project_settings();
        }
        let right = r.right() - 15.;
        let export_width = if compact { 76. } else { 99. };
        if button(
            ui,
            box_at(right - export_width, y - 16., export_width, 32.),
            if compact { "" } else { ic::EXPORT },
            "Export",
            true,
            "Export mix, stems or MIDI",
        )
        .clicked()
        {
            self.show_export();
        }
        let gear = right - export_width - 26.;
        if btn(
            ui,
            center(gear, y, 31., 32.),
            ic::GEAR_SIX,
            "Audio and MIDI settings",
            false,
        )
        .clicked()
        {
            self.settings();
        }
        self.monitor_button(ui, gear, y, gear - clock.right());
    }
    fn project_menu(&mut self, ui: &mut Ui) {
        if menu(ui, ic::FILE_PLUS, "New project", "⌘ N") {
            self.ask_new(false);
        }
        if menu(ui, ic::FOLDER_OPEN, "Open project…", "⌘ O") {
            self.ask_open();
        }
        if menu(ui, ic::FLOPPY_DISK, "Save", "⌘ S") {
            self.save(false);
        }
        if menu(ui, ic::FLOPPY_DISK_BACK, "Save as…", "⇧ ⌘ S") {
            self.save(true);
        }
        if self.recovery_available()
            && menu(ui, ic::CLOCK_COUNTER_CLOCKWISE, "Recover autosave", "")
        {
            self.recover();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.journal.available().is_some() && menu(ui, ic::WAVEFORM, "Recover last take", "") {
            self.request(dialogs::Next::RecoverTake);
        }
        ui.separator();
        if menu(ui, ic::FILE_AUDIO, "Import audio or MIDI…", "⌘ I") {
            self.import_dialog();
        }
        if menu(ui, ic::WAVEFORM, "Project Media…", "⌘ B") {
            self.show_media();
        }
        if menu(ui, ic::EXPORT, "Export…", "⇧ ⌘ E") {
            self.show_export();
        }
        if menu(ui, ic::PENCIL_SIMPLE, "Rename project", "") {
            self.rename(Name::Project);
        }
        if menu(ui, ic::WAVE_SINE, "Tempo map…", "⌘ ⇧ M") {
            self.tempo_map();
        }
        if menu(ui, ic::METRONOME, "Time signatures…", "") {
            self.meter_map();
        }
        if menu(ui, ic::METRONOME, "Project settings", "") {
            self.project_settings();
        }
        if menu(ui, ic::MUSIC_NOTES, "Open starter session", "") {
            self.ask_new(true);
        }
        ui.separator();
        if menu(ui, ic::MAGNIFYING_GLASS, "Quick search", "⌘ /") {
            self.find();
        }
        if menu(ui, ic::KEYBOARD, "Keyboard shortcuts", "F1") {
            self.dialog = Some(Dialog::Help);
        }
        if menu(ui, ic::GEAR_SIX, "Audio & MIDI", "⌘ ,") {
            self.settings();
        }
    }
    pub(super) fn add_menu(&mut self, ui: &mut Ui) {
        for voice in Voice::ALL {
            if menu(
                ui,
                voice_icon(voice),
                voice.label(),
                if voice == Voice::Audio { "⌘ T" } else { "" },
            ) {
                self.new_track(voice);
            }
        }
        ui.separator();
        if menu(ui, ic::FILE_ARROW_UP, "Import audio or MIDI…", "") {
            self.import_dialog();
        }
    }
    pub(super) fn fit_arrangement(&mut self) {
        self.view.arrangement.start = 0.;
        self.view.arrangement.span =
            (self.p().end() + self.bar_shift(self.p().end(), 0.5)).max(self.p().bars().beat(5.));
    }
    pub(super) fn tools(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        let y = r.center().y;
        fill(&p, r, 0, BAR);
        let left = r.left() + self.header_width;
        vline(&p, left - 1., r.top(), r.bottom(), LINE);
        strong(
            &p,
            pos2(r.left() + 17., y),
            Align2::LEFT_CENTER,
            "Tracks",
            14.,
            TEXT,
        );
        let count = center(r.left() + 82., y, 23., 19.);
        fill(&p, count, 5, RAISED);
        strong(
            &p,
            count.center(),
            Align2::CENTER_CENTER,
            self.p().tracks.len(),
            11.5,
            SOFT,
        );
        if btn(
            ui,
            center(left - 62., y, 28., 28.),
            ic::FILE_ARROW_UP,
            "Import audio or MIDI · Cmd/Ctrl I",
            false,
        )
        .clicked()
        {
            self.import_dialog();
        }
        let add = btn(
            ui,
            center(left - 25., y, 28., 28.),
            ic::PLUS,
            "Add track",
            false,
        );
        if !add.hovered() {
            border(&p, add.rect, 5, RULE);
        }
        popup(&add, 215., |ui| self.add_menu(ui));
        let mut x = left + 22.;
        for (redo, glyph) in [(false, ic::ARROW_U_UP_LEFT), (true, ic::ARROW_U_UP_RIGHT)] {
            let label = if redo {
                self.session.redo_label()
            } else {
                self.session.undo_label()
            };
            let tooltip = format!(
                "{} {}",
                if redo { "Redo" } else { "Undo" },
                label.unwrap_or("")
            );
            if label.is_some() {
                if btn(ui, center(x, y, 29., 29.), glyph, &tooltip, false).clicked() {
                    self.undo(redo);
                }
            } else {
                icon(&p, pos2(x, y), glyph, 18., DIM);
            }
            x += 32.;
        }
        vline(&p, x - 9., y - 10., y + 10., RULE);
        x += 17.;
        for (tool, glyph, title) in [
            (Tool::Select, ic::CURSOR, "Select and move · 1"),
            (Tool::Draw, ic::PENCIL_SIMPLE, "Draw · 2"),
            (Tool::Split, ic::SCISSORS, "Split · 3"),
            (Tool::Erase, ic::ERASER, "Erase · 4"),
        ] {
            let r = center(x, y, 31., 29.);
            if btn(ui, r, glyph, title, self.view.tool == tool).clicked() {
                self.view.tool = tool;
            }
            x += 34.;
        }
        vline(&p, x - 6., y - 10., y + 10., RULE);
        x += 21.;
        let line = btn(
            ui,
            center(x, y, 31., 29.),
            ic::BEZIER_CURVE,
            "Show automation · A",
            self.view.automation.is_some(),
        );
        if line.clicked() {
            self.view.automation = if self.view.automation.is_some() {
                None
            } else {
                Some(Target::Mix(Lane::Volume))
            };
        }
        x += 34.;
        if let Some(lane) = self.view.automation {
            let r = box_at(x - 13., y - 13., 82., 26.);
            let choice = hit(ui, r, "automation lane", "Automation parameter");
            text(
                &p,
                pos2(r.left() + 5., y),
                Align2::LEFT_CENTER,
                lane.label(),
                12.,
                MINT,
            );
            icon(&p, pos2(r.right() - 13., y), ic::CARET_DOWN, 12., MINT);
            popup(&choice, 204., |ui| {
                for target in Lane::ALL {
                    if menu(ui, "", target.label(), "") {
                        self.view.automation = Some(Target::Mix(target));
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.view.touch_write, "Touch write");
                let id = self.view.track;
                if lane
                    .points(self.p(), id)
                    .is_ok_and(|curve| !curve.is_empty())
                    && menu(ui, ic::TRASH, "Clear selected lane", "")
                {
                    self.clear_curve(id, lane);
                }
                ui.separator();
                ui.label(
                    RichText::new("Use the curve icons in Devices to automate insert controls.")
                        .color(SUB)
                        .size(12.),
                );
            });
            x += 85.;
            if ui.max_rect().width() > 955. {
                let area = box_at(x - 15., y - 13., 62., 26.);
                let active = self.view.touch_write;
                let mode = hit(
                    ui,
                    area,
                    "write automation",
                    "Trim shifts an existing curve · Touch writes fader and knob moves at the playhead",
                );
                let fg = if active { RED } else { SOFT };
                fill(&p, area, 5, if active { tint(RED, 35) } else { RAISED });
                strong(
                    &p,
                    area.center(),
                    Align2::CENTER_CENTER,
                    if active { "Touch" } else { "Trim" },
                    11.5,
                    fg,
                );
                if mode.clicked() {
                    self.view.touch_write = !active;
                }
                x += 68.;
            }
        }
        if btn(
            ui,
            center(x, y, 31., 29.),
            ic::FLAG_PENNANT,
            "Add marker at playhead",
            false,
        )
        .clicked()
        {
            self.marker(self.snap_song(self.beat()).max(0.));
        }
        if r.width() > 1050. {
            x += 34.;
            if btn(
                ui,
                center(x, y, 31., 29.),
                ic::ARROW_LINE_RIGHT,
                "Follow playback",
                self.view.follow,
            )
            .clicked()
            {
                self.view.follow = !self.view.follow;
            }
        }
        let right = r.right() - 22.;
        let full = r.width() > 1080.;
        if btn(
            ui,
            center(right, y, 30., 29.),
            ic::ARROWS_OUT_LINE_HORIZONTAL,
            "Fit arrangement",
            false,
        )
        .clicked()
        {
            self.fit_arrangement();
        }
        let zx = right - 38.;
        let size = if full { 95. } else { 34. };
        for (x, glyph, factor) in [(zx - size, ic::MINUS, 1.25), (zx, ic::PLUS, 0.8)] {
            if btn(
                ui,
                center(x, y, 25., 25.),
                glyph,
                if factor < 1. { "Zoom in" } else { "Zoom out" },
                false,
            )
            .clicked()
            {
                self.view.arrangement.zoom(factor, 0.5);
            }
        }
        if full {
            let bar = center(zx - size * 0.5, y, size - 30., 16.);
            let zoom = ui
                .interact(bar, ui.id().with("zoom"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            if zoom.is_pointer_button_down_on()
                && let Some(pos) = zoom.interact_pointer_pos()
            {
                let k = ((pos.x - bar.left()) / bar.width()).clamp(0., 1.);
                let scale = 2f64.powf((9. - k * 7.) as f64) / self.view.arrangement.span;
                self.view.arrangement.zoom(scale, 0.5);
            }
            let t = ((9. - self.view.arrangement.span.log2()) / 7.).clamp(0., 1.) as f32;
            fill(&p, center(bar.center().x, y, bar.width(), 3.), 1, RULE);
            p.circle_filled(
                pos2(bar.left() + t * bar.width(), y),
                4.4,
                if zoom.hovered() { MINT } else { SOFT },
            );
        }
        let sx = zx - size - 35.;
        vline(&p, sx + 12., y - 10., y + 10., RULE);
        let label = GRIDS
            .iter()
            .find(|(_, g)| !self.view.bar_grid && (*g - self.view.grid).abs() < 0.00001)
            .map_or("1 bar", |g| g.0);
        let grid = hit(
            ui,
            box_at(sx - 56., y - 14., 62., 28.),
            "grid",
            "Grid resolution",
        );
        text(
            &p,
            pos2(sx - 29., y),
            Align2::CENTER_CENTER,
            label,
            12.5,
            if grid.hovered() { TEXT } else { SOFT },
        );
        icon(&p, pos2(sx - 4., y), ic::CARET_DOWN, 12., SUB);
        popup(&grid, 128., |ui| {
            for (name, duration) in GRIDS {
                if menu(ui, if name == label { ic::CHECK } else { "" }, name, "") {
                    self.view.bar_grid = duration == 0.;
                    self.view.grid = if self.view.bar_grid {
                        self.p().bars().at(self.beat()).meter.bar()
                    } else {
                        duration
                    };
                    self.view.snap = true;
                }
            }
        });
        if btn(
            ui,
            center(sx - 75., y, 30., 29.),
            ic::MAGNET,
            "Snap to grid · G",
            self.view.snap,
        )
        .clicked()
        {
            self.view.snap = !self.view.snap;
        }
        if sx - 159. > x + 31.
            && btn(
                ui,
                center(sx - 158., y, 31., 29.),
                ic::MAGNIFYING_GLASS,
                "Find commands, tracks and clips · Cmd/Ctrl /",
                false,
            )
            .clicked()
        {
            self.find();
        }
        if sx - 120. > x + 28.
            && btn(
                ui,
                center(sx - 118., y, 31., 29.),
                ic::KEYBOARD,
                "Computer MIDI keyboard · K to enter, Esc to exit",
                self.view.keyboard,
            )
            .clicked()
        {
            self.view.keyboard = !self.view.keyboard;
            self.all_off();
        }
        hline(&p, r.left(), r.right(), r.bottom() - 1., LINE);
    }
    pub(super) fn status(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter();
        let y = r.center().y;
        fill(p, r, 0, PANEL);
        hline(p, r.left(), r.right(), r.top(), EDGE);
        let (state, c) = if self.locked() {
            ("Recording", RED)
        } else if self.playing() {
            ("Playing", MINT)
        } else {
            ("Stopped", SUB)
        };
        p.circle_filled(pos2(r.left() + 14., y), 3., c);
        text(
            p,
            pos2(r.left() + 25., y),
            Align2::LEFT_CENTER,
            state,
            11.,
            c,
        );
        vline(p, r.left() + 96., y - 6., y + 6., RULE);
        let mut msg = if let Some(region) = self.take.as_ref().and_then(|t| t.repeats) {
            let pass = ((self.audio.client.record_beat() - region.start).max(0.) / region.len())
                .floor() as usize
                + 1;
            format!(
                "Pass {:02}   ·   Stop to choose takes",
                pass.min(MAX_PASSES)
            )
        } else if self.view.keyboard && self.is_kit() {
            "Drum kit   ·   A S D F G H J K to play   ·   Shift accents   ·   Esc to exit"
                .to_owned()
        } else if self.view.keyboard {
            format!(
                "MIDI keyboard   ·   A – K to play   ·   Z / X octave   ·   C{}   ·   Esc to exit",
                self.view.octave
            )
        } else if self.hint.is_empty() {
            "Double-click to edit   ·   Right-click for actions   ·   F1 shortcuts".to_string()
        } else {
            self.hint.clone()
        };
        let mut color = SUB;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(action) = self.live.as_ref().and_then(|l| l.operation()) {
            msg = match action {
                "render" => "Agent rendering audio   ·   Esc to cancel".into(),
                "consolidate" => "Agent joining clips   ·   Esc to cancel".into(),
                "stretch_audio" => "Agent stretching audio   ·   Esc to cancel".into(),
                "bounce_track" => "Agent bouncing track   ·   Esc to cancel".into(),
                "analyze" => "Agent measuring levels   ·   Esc to cancel".into(),
                "export_midi" => "Agent exporting MIDI…".into(),
                "import" => "Agent importing media…".into(),
                "save" => "Agent saving a snapshot…".into(),
                "apply" => "Agent preparing edits…".into(),
                _ => "Agent inspecting the project…".into(),
            };
            color = MINT;
        }
        if let Some(error) = &self.audio.issue {
            msg = format!("Offline · {error}");
            color = AMBER;
        }
        if self.audio.client.plugin_fault() {
            msg = "Plugin bypassed · Check Devices".into();
            color = AMBER;
        }
        if let Some(n) = &self.notice {
            msg = n.message.clone();
            color = if n.error { RED } else { MINT };
        }
        let right = r.right();
        label_fit(
            p,
            box_at(r.left() + 111., r.top(), r.width() - 462., r.height()),
            &msg,
            11.,
            color,
            false,
        );
        let device = hit(
            ui,
            box_at(right - 335., r.top(), 334., r.height()),
            "audio status",
            "Audio and MIDI settings",
        );
        let label = format!(
            "{}   ·   {} kHz",
            self.audio.output,
            self.audio.client.rate as f64 / 1000.
        );
        let color = if device.hovered() { TEXT } else { SUB };
        label_fit(
            p,
            box_at(right - 321., r.top(), 214., r.height()),
            &label,
            11.,
            color,
            false,
        );
        vline(p, right - 99., y - 6., y + 6., RULE);
        icon(p, pos2(right - 81., y), ic::PULSE, 14., color);
        mono(
            p,
            pos2(right - 12., y),
            Align2::RIGHT_CENTER,
            format!("DSP {:2.0}%", self.audio.client.load() * 100.),
            11.,
            color,
        );
        if device.clicked() {
            self.settings();
        }
    }
}
