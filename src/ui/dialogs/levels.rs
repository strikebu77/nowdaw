use super::*;
use dsp::Analysis;
use files::Measurement;

pub(in crate::ui) struct Levels {
    source: Measurement,
    levels: Analysis,
    adjust: bool,
    target: f64,
    ceiling: f64,
}

impl Dialog {
    pub(in crate::ui) fn levels(source: Measurement, levels: Analysis) -> Self {
        Self::Levels(Box::new(Levels {
            source,
            levels,
            adjust: false,
            target: -14.,
            ceiling: -1.,
        }))
    }
}

fn db(v: f64) -> Option<f64> {
    (v > 0.).then(|| 20. * v.log10())
}
fn number(value: Option<f64>) -> String {
    value.map_or_else(|| "—".into(), |x| format!("{x:.1}"))
}

fn meters(ui: &mut Ui, a: Analysis) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 170.), Sense::hover());
    let p = ui.painter();
    let top = r.top();
    let left = r.left();
    let tp = a.max_dbtp();
    let tp_color = if tp.is_some_and(|x| x > 0.) {
        RED
    } else {
        TEXT
    };
    let width = (r.width() - 16.) / 3.;
    for (i, (title, value, color)) in [
        ("Integrated · LUFS", a.integrated_lufs, MINT),
        ("True peak · dBTP", tp, tp_color),
        ("Range · LU", a.loudness_range_lu, TEXT),
    ]
    .into_iter()
    .enumerate()
    {
        let x = left + i as f32 * (width + 8.);
        fill(p, box_at(x, top, width, 69.), 6, BG);
        text(
            p,
            pos2(x + 13., top + 17.),
            Align2::LEFT_CENTER,
            title,
            12.,
            SUB,
        );
        strong(
            p,
            pos2(x + 12., top + 44.),
            Align2::LEFT_CENTER,
            number(value),
            25.,
            color,
        );
    }
    let y = top + 92.;
    let end = r.right() - 142.;
    let x = left + 24.;
    let px = |level: f64| x + ((level as f32 + 48.) / 54.).clamp(0., 1.) * (end - x);
    for level in [-48., -36., -24., -12., 0.] {
        text(
            p,
            pos2(px(level), y),
            Align2::CENTER_CENTER,
            level,
            10.,
            SUB,
        );
    }
    for (caption, right) in [("RMS", r.right() - 76.), ("Peak", r.right() - 11.)] {
        text(p, pos2(right, y), Align2::RIGHT_CENTER, caption, 11., SUB);
    }
    for i in 0..2 {
        let cy = y + 24. + i as f32 * 25.;
        let peak = db(a.peak[i] as f64);
        let rms = db(a.rms[i]);
        let peak_x = px(peak.unwrap_or(-48.));
        strong(
            p,
            pos2(left, cy),
            Align2::LEFT_CENTER,
            ["L", "R"][i],
            12.,
            TEXT,
        );
        fill(p, box_at(x, cy - 5., end - x, 10.), 2, BG);
        fill(
            p,
            box_at(x, cy - 5., peak_x - x, 10.),
            2,
            MINT.gamma_multiply(0.35),
        );
        fill(
            p,
            box_at(x, cy - 5., px(rms.unwrap_or(-48.)) - x, 10.),
            2,
            MINT,
        );
        if peak_x > px(0.) {
            fill(p, box_at(px(0.), cy - 5., peak_x - px(0.), 10.), 1, RED);
        }
        vline(p, px(0.), cy - 7., cy + 7., SOFT);
        if peak_x > x {
            vline(p, peak_x, cy - 5., cy + 5., TEXT);
        }
        mono(
            p,
            pos2(r.right() - 76., cy),
            Align2::RIGHT_CENTER,
            number(rms),
            13.,
            TEXT,
        );
        mono(
            p,
            pos2(r.right() - 11., cy),
            Align2::RIGHT_CENTER,
            number(peak),
            13.,
            if a.peak[i] > 1. { RED } else { TEXT },
        );
    }
    let corr = a
        .correlation
        .map_or_else(|| "—".to_string(), |v| format!("{v:+.2}"));
    text(
        p,
        pos2(left, r.bottom() - 4.),
        Align2::LEFT_CENTER,
        format!("Stereo correlation   {corr}"),
        12.,
        if a.correlation.is_some_and(|c| c < 0.) {
            AMBER
        } else {
            SUB
        },
    );
    text(
        p,
        pos2(r.right(), r.bottom() - 4.),
        Align2::RIGHT_CENTER,
        format!("{} frames over 0 dBFS", a.over_range_frames),
        12.,
        if a.over_range_frames > 0 { RED } else { SUB },
    );
}

impl Studio {
    pub(super) fn levels_dialog(&mut self, ui: &mut Ui, panel: &mut Levels) -> bool {
        ui.set_width(480.);
        let a = panel.levels;
        ui.horizontal(|ui| {
            ui.heading("Mix levels");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                muted(
                    ui,
                    &format!(
                        "{}   ·   {} kHz   ·   {:.2} s",
                        self.files.mode.label(),
                        a.rate as f32 / 1000.,
                        a.frames as f64 / a.rate as f64
                    ),
                );
            });
        });
        ui.add_space(5.);
        meters(ui, a);
        ui.separator();
        let available = a.integrated_lufs.is_some();
        ui.horizontal(|ui| {
            ui.add_enabled(
                available,
                Checkbox::new(&mut panel.adjust, "Match loudness"),
            );
            ui.add_enabled_ui(available && panel.adjust, |ui| {
                ui.label("Target");
                ui.add(
                    DragValue::new(&mut panel.target)
                        .range(-36.0..=-5.)
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix(" LUFS"),
                );
                ui.label("Ceiling");
                ui.add(
                    DragValue::new(&mut panel.ceiling)
                        .range(-24.0..=0.)
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix(" dBTP"),
                );
            });
        });
        let gain = a.match_gain(panel.target, panel.ceiling).ok().flatten();
        if let (true, Some(gain), Some(input), Some(peak)) =
            (panel.adjust, gain, a.integrated_lufs, a.max_dbtp())
        {
            let hint = if input + gain < panel.target - 0.01 {
                "  ·  Gain capped"
            } else {
                ""
            };
            ui.label(
                RichText::new(format!(
                    "Export  {gain:+.1} dB   ·   Est. {:.1} LUFS   ·   {:.1} dBTP{hint}",
                    input + gain,
                    peak + gain
                ))
                .color(MINT),
            );
        } else if available {
            muted(
                ui,
                "Match applies a constant gain to this export. The project stays unchanged.",
            );
        } else {
            muted(
                ui,
                "The signal is too quiet or too short to measure integrated loudness.",
            );
        }
        let current = panel.source == self.measurement();
        if !current {
            ui.colored_label(AMBER, "The mix changed. Go back to measure it again.");
        }
        ui.add_space(4.);
        let mut done = false;
        ui.horizontal(|ui| {
            if ui.button("Back").clicked() {
                self.dialog = Some(Dialog::Export);
                done = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(current && (!panel.adjust || gain.is_some()), |ui| {
                    if primary(ui, "Export…") {
                        let result = self.do_export(if panel.adjust {
                            gain.unwrap_or_default()
                        } else {
                            0.
                        });
                        self.check(result);
                        done = true;
                    }
                });
                done |= ui.button("Cancel").clicked();
            });
        });
        done
    }
}
