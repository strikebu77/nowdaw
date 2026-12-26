use eframe::egui::*;
pub use egui_phosphor::{fill as solid, regular as ic};
use nowdaw_engine::{Voice, dsp::to_db};

pub const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const BG: Color32 = rgb(0x121418);
pub const PANEL: Color32 = rgb(0x1b1e24);
pub const BAR: Color32 = rgb(0x20232b);
pub const RAISED: Color32 = rgb(0x2a2e37);
pub const HOVER: Color32 = rgb(0x363b46);
pub const EDGE: Color32 = rgb(0x30343e);
pub const RULE: Color32 = rgb(0x393e49);
pub const LINE: Color32 = rgb(0x0d0f12);
pub const TEXT: Color32 = rgb(0xeff1f5);
pub const SOFT: Color32 = rgb(0xb9c0cc);
pub const SUB: Color32 = rgb(0x929aa9);
pub const DIM: Color32 = rgb(0x717a8c);
pub const MINT: Color32 = rgb(0x60e5bc);
pub const INK: Color32 = rgb(0x0b2821);
pub const RED: Color32 = rgb(0xff6473);
pub const AMBER: Color32 = rgb(0xffc15c);
pub const CATALOG: [Color32; 10] = {
    let mut colors = [MINT; 10];
    let mut i = 0;
    while i < colors.len() {
        colors[i] = rgb(nowdaw_engine::COLORS[i]);
        i += 1;
    }
    colors
};
pub const MONO: FontFamily = FontFamily::Monospace;

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "ui".into(),
        FontData::from_static(include_bytes!("../../assets/Inter-450.ttf")).into(),
    );
    fonts.font_data.insert(
        "strong".into(),
        FontData::from_static(include_bytes!("../../assets/Inter-650.ttf")).into(),
    );
    fonts.font_data.insert(
        "icons".into(),
        egui_phosphor::Variant::Regular.font_data().into(),
    );
    fonts.font_data.insert(
        "filled".into(),
        egui_phosphor::Variant::Fill.font_data().into(),
    );
    let mut normal = fonts.families[&FontFamily::Proportional].clone();
    normal.insert(0, "ui".into());
    normal.push("icons".into());
    fonts
        .families
        .insert(FontFamily::Proportional, normal.clone());
    for name in ["strong", "icons", "filled"] {
        let mut keys = normal.clone();
        keys.insert(0, name.into());
        fonts.families.insert(FontFamily::Name(name.into()), keys);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(ThemePreference::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals = Visuals::dark();
        s.visuals.panel_fill = PANEL;
        s.visuals.window_fill = BAR;
        s.visuals.window_corner_radius = CornerRadius::same(10);
        s.visuals.menu_corner_radius = CornerRadius::same(8);
        s.visuals.window_stroke = Stroke::new(1., RULE);
        s.visuals.extreme_bg_color = BG;
        s.visuals.override_text_color = Some(TEXT);
        s.visuals.selection.bg_fill = mix(PANEL, MINT, 0.3);
        s.visuals.selection.stroke = Stroke::new(1., MINT);
        s.visuals.widgets.inactive.weak_bg_fill = RAISED;
        s.visuals.widgets.inactive.bg_fill = RAISED;
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1., RULE);
        s.visuals.widgets.hovered.weak_bg_fill = HOVER;
        s.visuals.widgets.hovered.bg_fill = HOVER;
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(1., SUB);
        s.visuals.widgets.active.bg_fill = mix(BAR, MINT, 0.2);
        s.visuals.widgets.active.bg_stroke = Stroke::new(1., MINT);
        s.spacing.item_spacing = vec2(7., 7.);
        s.spacing.button_padding = vec2(10., 7.);
        s.spacing.interact_size.y = 29.;
        s.spacing.window_margin = Margin::same(18);
        s.spacing.menu_margin = Margin::same(6);
        s.interaction.tooltip_delay = 0.45;
        s.text_styles.insert(TextStyle::Heading, bold(17.));
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(13.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(13.));
    });
}
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |v: u8, w: u8| (v as f32 + (w as f32 - v as f32) * t.clamp(0., 1.)) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}
pub fn tint(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}
pub fn box_at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w.max(0.), h.max(0.)))
}
pub fn center(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_center_size(pos2(x, y), vec2(w, h))
}
pub fn fill(p: &Painter, r: Rect, radius: u8, c: Color32) {
    if r.is_positive() {
        p.rect_filled(r, radius, c);
    }
}
pub fn border(p: &Painter, r: Rect, radius: u8, c: Color32) {
    if r.is_positive() {
        p.rect_stroke(r, radius, Stroke::new(1., c), StrokeKind::Inside);
    }
}
pub fn hline(p: &Painter, x: f32, end: f32, y: f32, c: Color32) {
    p.hline(x..=end, y.round() + 0.5, Stroke::new(1., c));
}
pub fn vline(p: &Painter, x: f32, y: f32, end: f32, c: Color32) {
    p.vline(x.round() + 0.5, y..=end, Stroke::new(1., c));
}
pub fn text(p: &Painter, pos: Pos2, align: Align2, s: impl ToString, size: f32, c: Color32) {
    p.text(pos, align, s.to_string(), FontId::proportional(size), c);
}
pub fn strong(p: &Painter, pos: Pos2, align: Align2, s: impl ToString, size: f32, c: Color32) {
    p.text(pos, align, s.to_string(), bold(size), c);
}
pub fn mono(p: &Painter, pos: Pos2, align: Align2, s: impl ToString, size: f32, c: Color32) {
    p.text(pos, align, s.to_string(), FontId::new(size, MONO), c);
}
pub fn icon(p: &Painter, pos: Pos2, s: &str, size: f32, c: Color32) {
    p.text(
        pos,
        Align2::CENTER_CENTER,
        s,
        FontId::new(size, FontFamily::Name("icons".into())),
        c,
    );
}
pub fn filled_icon(p: &Painter, pos: Pos2, s: &str, size: f32, c: Color32) {
    p.text(
        pos,
        Align2::CENTER_CENTER,
        s,
        FontId::new(size, FontFamily::Name("filled".into())),
        c,
    );
}
pub fn label_fit(p: &Painter, r: Rect, label: &str, size: f32, c: Color32, heavy: bool) {
    if r.width() < 6. {
        return;
    }
    let font = if heavy {
        bold(size)
    } else {
        FontId::proportional(size)
    };
    let mut job = text::LayoutJob::simple_singleline(label.to_string(), font, c);
    job.wrap = epaint::text::TextWrapping::truncate_at_width(r.width());
    let g = p.layout_job(job);
    p.galley(pos2(r.left(), r.center().y - g.size().y * 0.5), g, c);
}
pub fn hit(ui: &Ui, r: Rect, id: impl std::hash::Hash, tip: &str) -> Response {
    let resp = ui
        .interact(r, ui.make_persistent_id(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if tip.is_empty() {
        resp
    } else {
        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tip));
        resp.on_hover_text(tip)
    }
}
pub fn btn(ui: &Ui, r: Rect, glyph: &str, tip: &str, selected: bool) -> Response {
    let response = hit(ui, r, (glyph, tip, r.min.x as i32, r.min.y as i32), tip);
    let p = ui.painter();
    let hover = response.hovered() || response.has_focus();
    if selected {
        fill(p, r, 5, mix(BAR, MINT, if hover { 0.25 } else { 0.14 }));
    } else if hover {
        fill(p, r, 5, HOVER);
    }
    icon(
        p,
        r.center(),
        glyph,
        18.,
        if selected {
            MINT
        } else if hover {
            TEXT
        } else {
            SOFT
        },
    );
    response
}
pub fn button(ui: &Ui, r: Rect, glyph: &str, label: &str, primary: bool, tip: &str) -> Response {
    let resp = hit(ui, r, (glyph, label, r.min.x as i32, r.min.y as i32), tip);
    let p = ui.painter();
    let bg = if primary {
        if resp.hovered() {
            mix(MINT, TEXT, 0.2)
        } else {
            MINT
        }
    } else if resp.hovered() {
        HOVER
    } else {
        RAISED
    };
    let fg = if primary { INK } else { TEXT };
    fill(p, r, 6, bg);
    if !primary {
        border(p, r, 6, RULE);
    }
    let g = p.layout_no_wrap(label.to_string(), bold(12.5), fg);
    let space = if glyph.is_empty() { 0. } else { 22. };
    let x = r.center().x - (space + g.size().x) * 0.5;
    if !glyph.is_empty() {
        icon(p, pos2(x + 8., r.center().y), glyph, 16., fg);
    }
    p.galley(pos2(x + space, r.center().y - g.size().y * 0.5), g, fg);
    resp
}
pub fn menu(ui: &mut Ui, glyph: &str, label: &str, key: &str) -> bool {
    let (r, response) =
        ui.allocate_exact_size(vec2(ui.available_width().max(170.), 30.), Sense::click());
    if response.hovered() || response.has_focus() {
        fill(ui.painter(), r, 5, HOVER);
    }
    let p = ui.painter();
    let y = r.center().y;
    if !glyph.is_empty() {
        icon(p, pos2(r.left() + 15., y), glyph, 16., SOFT);
    }
    text(
        p,
        pos2(r.left() + if glyph.is_empty() { 10. } else { 32. }, y),
        Align2::LEFT_CENTER,
        label,
        12.5,
        TEXT,
    );
    if !key.is_empty() {
        let shortcut;
        let key = if ui.ctx().os() == eframe::egui::os::OperatingSystem::Mac {
            key
        } else {
            shortcut = key.replace("⌘ ", "Ctrl ").replace("⇧ ", "Shift ");
            &shortcut
        };
        text(
            p,
            pos2(r.right() - 10., y),
            Align2::RIGHT_CENTER,
            key,
            11.,
            SUB,
        );
    }
    if response.clicked() {
        ui.close();
        true
    } else {
        false
    }
}
pub fn popup(resp: &Response, width: f32, contents: impl FnOnce(&mut Ui)) {
    Popup::menu(resp).width(width).gap(5.).show(|ui| {
        ui.spacing_mut().item_spacing.y = 1.;
        ui.set_min_width(width - 12.);
        contents(ui);
    });
}
pub fn voice_icon(voice: Voice) -> &'static str {
    match voice {
        Voice::Audio => ic::WAVEFORM,
        Voice::Bus => ic::STACK,
        Voice::Drums => ic::EQUALIZER,
        Voice::Bass => ic::WAVE_SINE,
        Voice::Keys => ic::PIANO_KEYS,
        Voice::Lead => ic::WAVE_SAWTOOTH,
        Voice::Pad => ic::WAVES,
        Voice::Pluck => ic::GUITAR,
        Voice::Sampler => ic::VINYL_RECORD,
    }
}
pub fn fmt_db(v: f32) -> String {
    if v <= -89.99 {
        "−∞ dB".into()
    } else {
        format!("{v:.1} dB")
    }
}
pub fn fmt_pan(v: f32) -> String {
    if v.abs() < 0.005 {
        "C".into()
    } else {
        format!("{}{:.0}", if v < 0. { "L" } else { "R" }, v.abs() * 100.)
    }
}
pub fn pitch_class(k: u8) -> &'static str {
    [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ][k as usize % 12]
}
pub fn note_name(k: u8) -> String {
    format!("{}{}", pitch_class(k), k as i16 / 12 - 1)
}
pub fn dark_key(key: u8) -> bool {
    matches!(key % 12, 1 | 3 | 6 | 8 | 10)
}
pub fn meter(p: &Painter, r: Rect, levels: [f32; 2], vertical: bool) {
    for (n, level) in levels.into_iter().enumerate() {
        let value = ((to_db(level) + 54.) / 57.).clamp(0., 1.);
        let y = r.top() + n as f32 * (r.height() + 2.) / 2.;
        let x = r.left() + n as f32 * (r.width() + 2.) / 2.;
        let cell = if vertical {
            box_at(x, r.top(), (r.width() - 2.) / 2., r.height())
        } else {
            box_at(r.left(), y, r.width(), (r.height() - 2.) / 2.)
        };
        fill(p, cell, 1, BG);
        for (start, end, color) in [(0., 0.78, MINT), (0.78, 0.945, AMBER), (0.945, 1., RED)] {
            if value <= start {
                continue;
            }
            let end = value.min(end);
            let area = if vertical {
                box_at(
                    cell.left(),
                    cell.bottom() - cell.height() * end,
                    cell.width(),
                    cell.height() * (end - start),
                )
            } else {
                box_at(
                    cell.left() + start * cell.width(),
                    cell.top(),
                    cell.width() * (end - start),
                    cell.height(),
                )
            };
            fill(p, area, 1, color);
        }
    }
}
pub fn dial(p: &Painter, origin: Pos2, r: f32, value: f32, c: Color32, bipolar: bool) {
    let angle = |v: f32| std::f32::consts::PI * (0.74 + 1.52 * v);
    let arc = |a: f32, b: f32, color: Color32| {
        let points = (0..=24)
            .map(|i| origin + Vec2::angled(angle(a + (b - a) * i as f32 / 24.)) * r)
            .collect();
        p.line(points, Stroke::new(if r < 12. { 1.6 } else { 2.6 }, color));
    };
    arc(0., 1., RULE);
    arc(if bipolar { 0.5 } else { 0. }, value, c);
    p.circle_filled(origin, (r - 2.7).max(0.), rgb(0x333842));
    let dir = Vec2::angled(angle(value));
    p.line_segment(
        [origin + dir * (r * 0.3), origin + dir * (r - 1.6)],
        Stroke::new(1.7, TEXT),
    );
}
pub fn playhead(p: &Painter, x: f32, y: f32, end: f32, c: Color32) {
    let x = x.round() + 0.5;
    p.line_segment([pos2(x, y), pos2(x, end)], Stroke::new(1.25, c));
    p.add(Shape::convex_polygon(
        vec![
            pos2(x - 5.5, y),
            pos2(x + 5.5, y),
            pos2(x + 5.5, y + 7.),
            pos2(x, y + 12.),
            pos2(x - 5.5, y + 7.),
        ],
        c,
        Stroke::NONE,
    ));
}
