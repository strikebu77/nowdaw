use super::*;

/// Draw the same clipped fade on a region and in its detailed editor.
pub(super) fn draw_fade(p: &Painter, clip: &Clip, edge: usize, rect: Rect, width: f32, shade: u8) {
    let (extent, low, high) = clip.fade_line(edge);
    if extent <= 0. || !rect.is_positive() {
        return;
    }
    let start = if edge == 0 { rect.left() } else { rect.right() };
    let distance = rect.width() * (extent / clip.length) as f32 * if edge == 0 { 1. } else { -1. };
    let shape = clip.fade_curves[edge];
    let steps = if shape == FadeCurve::Linear {
        1
    } else {
        (distance.abs() / 4.).ceil().clamp(2., 40.) as usize
    };
    let mut mesh = Mesh::default();
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let fraction = i as f32 / steps as f32;
        let value = shape.level(low + (high - low) * fraction);
        let x = start + fraction * distance;
        let y = rect.bottom() - rect.height() * value;
        points.push(pos2(x, y));
        mesh.colored_vertex(pos2(x, rect.top()), tint(BG, shade));
        mesh.colored_vertex(pos2(x, y), tint(BG, shade));
        if i > 0 {
            let j = i as u32 * 2;
            mesh.add_triangle(j - 2, j - 1, j);
            mesh.add_triangle(j - 1, j, j + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(points, Stroke::new(width, TEXT)));
}

type TransitionPreview = Result<(FadeCurve, f64), String>;

pub(super) struct Join {
    ids: Vec<Id>,
    curve: Option<FadeCurve>,
    ms: f64,
    preview: Option<(u64, TransitionPreview)>,
}

impl Studio {
    pub(super) fn join_dialog(&mut self, mut ids: Vec<Id>) {
        if ids.len() < 2 {
            self.notify("Select adjoining audio clips on one track");
            return;
        }
        ids.sort_by(|a, b| {
            let start = |id: &Id| self.p().clip(*id).map_or(0., |c| c.beat);
            start(a).total_cmp(&start(b))
        });
        self.dialog = Some(Dialog::Crossfade(Join {
            ids,
            curve: None,
            ms: 10.,
            preview: None,
        }));
    }
}

impl Join {
    pub(super) fn show(&mut self, ui: &mut Ui, studio: &mut Studio) -> bool {
        ui.heading("Crossfade");
        ui.horizontal(|ui| {
            for (name, shape) in [
                ("Auto", None),
                ("Linear", Some(FadeCurve::Linear)),
                ("Equal power", Some(FadeCurve::EqualPower)),
            ] {
                if ui.selectable_value(&mut self.curve, shape, name).changed() {
                    self.preview = None;
                }
            }
        });
        if ui
            .add(
                Slider::new(&mut self.ms, 0.5..=2000.)
                    .logarithmic(true)
                    .suffix(" ms")
                    .text("At a cut"),
            )
            .changed()
        {
            self.preview = None;
        }
        let revision = studio.session.revision();
        if self
            .preview
            .as_ref()
            .is_none_or(|(rev, _)| *rev != revision)
        {
            let result = (|| -> Result<_> {
                let mut draft = studio.p().clone();
                draft.crossfade(&self.ids, self.ms, self.curve)?;
                let left = draft.clip(self.ids[0])?;
                let right = draft.clip(self.ids[1])?;
                Ok((
                    left.fade_curves[1],
                    draft.timeline().duration(right.beat, left.end()) * 1000.,
                ))
            })();
            self.preview = Some((revision, result.map_err(|e| e.to_string())));
        }
        let (_, preview) = self.preview.as_ref().unwrap();
        match preview {
            Err(error) => {
                ui.colored_label(AMBER, error);
            }
            Ok((shape, length)) => {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 94.), Sense::hover());
                let p = ui.painter();
                fill(p, r, 5, BG);
                let graph = r.shrink(12.);
                for (reverse, color) in [(true, AMBER), (false, MINT)] {
                    let points = (0..=64)
                        .map(|i| {
                            let f = i as f32 / 64.;
                            let v = shape.level(if reverse { 1. - f } else { f });
                            pos2(
                                graph.left() + f * graph.width(),
                                graph.bottom() - v * graph.height(),
                            )
                        })
                        .collect();
                    p.add(Shape::line(points, Stroke::new(2., color)));
                }
                let caption = if self.ids.len() == 2 {
                    "Transition".into()
                } else {
                    format!("First of {} transitions", self.ids.len() - 1)
                };
                let name = if *shape == FadeCurve::Linear {
                    "Linear"
                } else {
                    "Equal power"
                };
                ui.label(format!("{caption}  ·  {name}  ·  {length:.2} ms"));
            }
        }
        ui.label(RichText::new("Overlapping clips use their full overlap. Auto chooses linear for a continuous recording and equal power for different signals.").size(12.).color(SUB));
        let mut done = false;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(
                    preview.is_ok(),
                    Button::new(RichText::new("Apply").color(INK).font(bold(13.))).fill(MINT),
                )
                .clicked()
            {
                done = studio
                    .edit("Crossfade", |p| p.crossfade(&self.ids, self.ms, self.curve))
                    .is_some();
            }
            done |= ui.button("Cancel").clicked();
        });
        done
    }
}
