use super::*;
use ListenMode::*;

fn name(mode: ListenMode) -> &'static str {
    match mode {
        Stereo => "Stereo",
        Mono => "Mono",
        Side => "Side",
        Left => "Left",
        Right => "Right",
        Swap => "Swap",
    }
}

impl Studio {
    pub(super) fn toggle_mono(&mut self) {
        self.monitor.mode = if self.monitor.mode == Mono {
            Stereo
        } else {
            Mono
        };
    }
    pub(super) fn monitor_button(&mut self, ui: &mut Ui, gear: f32, y: f32, width: f32) {
        if width < 50. {
            return;
        }
        let full = width > 138.;
        let x = gear - if full { 114. } else { 36. };
        let p = ui.painter().clone();
        let area = center(x, y, 31., 32.);
        let speaker = hit(
            ui,
            area,
            "listen controls",
            "Monitor output · Right-click to mute",
        );
        if speaker.secondary_clicked() {
            self.monitor.mute = !self.monitor.mute;
        }
        let m = self.monitor;
        let active = m != Monitor::default();
        let color = if m.mute {
            RED
        } else if m.dim {
            AMBER
        } else if active || speaker.hovered() {
            MINT
        } else {
            SOFT
        };
        if speaker.hovered() || active {
            fill(
                &p,
                area,
                6,
                if active {
                    mix(PANEL, color, 0.12)
                } else {
                    RAISED
                },
            );
        }
        let glyph = if m.mute {
            ic::SPEAKER_SLASH
        } else if m.gain_db() <= -12. {
            ic::SPEAKER_LOW
        } else {
            ic::SPEAKER_HIGH
        };
        icon(&p, area.center(), glyph, 17., color);
        if full {
            let r = box_at(gear - 96., y - 15., 75., 30.);
            let level = hit(ui, r, "output meter", "Open master channel");
            if active {
                let label = if m.mute {
                    "MUTED".to_owned()
                } else {
                    let mode = if m.dim && m.mode == Stereo {
                        "Dim"
                    } else {
                        name(m.mode)
                    };
                    if m.gain_db() == 0. {
                        mode.into()
                    } else {
                        format!("{mode}  {:.0} dB", m.gain_db())
                    }
                };
                strong(
                    &p,
                    pos2(r.left(), y - 7.),
                    Align2::LEFT_CENTER,
                    label,
                    10.5,
                    color,
                );
            }
            meter(
                &p,
                box_at(
                    r.left(),
                    if active { y + 1. } else { y - 5. },
                    r.width(),
                    10.,
                ),
                self.peaks[MAX_TRACKS],
                false,
            );
            if level.clicked() {
                self.view.master = true;
                self.view.pane(Pane::Mixer);
            }
        }
        Popup::menu(&speaker)
            .width(272.)
            .gap(6.)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.monitor_panel(ui));
    }

    fn monitor_panel(&mut self, ui: &mut Ui) {
        ui.set_width(260.);
        ui.spacing_mut().item_spacing = vec2(6., 6.);
        ui.add_space(3.);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Monitor output").font(bold(14.)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new("Listen only").color(MINT).size(11.5));
            });
        });
        ui.separator();
        for modes in [[Stereo, Mono, Side], [Left, Right, Swap]] {
            ui.horizontal(|ui| {
                for mode in modes {
                    let selected = self.monitor.mode == mode;
                    let tip = match mode {
                        Stereo => "Normal stereo playback",
                        Mono => "Sum left and right · Shift M",
                        Side => "Listen to the difference between channels",
                        Left => "Left channel in both ears",
                        Right => "Right channel in both ears",
                        Swap => "Reverse the stereo image",
                    };
                    if ui
                        .add_sized([82., 28.], Button::new(name(mode)).selected(selected))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.monitor.mode = mode;
                    }
                }
            });
        }
        ui.separator();
        ui.spacing_mut().slider_width = 178.;
        let slider = ui.add(
            Slider::new(&mut self.monitor.level_db, -60.0..=0.)
                .step_by(0.5)
                .fixed_decimals(1)
                .suffix(" dB"),
        );
        if slider.drag_stopped() || (slider.changed() && !ui.input(|i| i.pointer.any_down())) {
            self.save_preferences();
        }
        ui.horizontal(|ui| {
            if ui
                .add_sized(
                    [127., 29.],
                    Button::new("Dim  −18 dB").selected(self.monitor.dim),
                )
                .on_hover_text("Lower listening volume · Shift D")
                .clicked()
            {
                self.monitor.dim = !self.monitor.dim;
            }
            if ui
                .add_sized([127., 29.], Button::new("Mute").selected(self.monitor.mute))
                .on_hover_text("Silence speakers · Shift U")
                .clicked()
            {
                self.monitor.mute = !self.monitor.mute;
            }
        });
        ui.label(
            RichText::new("Recording and export levels stay fixed.")
                .size(11.5)
                .color(SUB),
        );
    }
}
