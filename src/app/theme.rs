//! Цвета, шрифты и мелкие элементы интерфейса.
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Response,
    RichText, Stroke, TextStyle, Ui, vec2,
};
use std::{sync::Arc, time::Duration};

pub const BACK: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1e);
pub const SIDE: Color32 = Color32::from_rgb(0x18, 0x18, 0x17);
pub const RAISED: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x29);
pub const HOVER: Color32 = Color32::from_rgb(0x36, 0x36, 0x33);
pub const LINE: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x37);
pub const TEXT: Color32 = Color32::from_rgb(0xe2, 0xe0, 0xd9);
pub const WEAK: Color32 = Color32::from_rgb(0xa3, 0xa1, 0x99);
pub const GOOD: Color32 = Color32::from_rgb(0x7f, 0xb8, 0x8a);
pub const WARN: Color32 = Color32::from_rgb(0xe0, 0xa3, 0x5c);
pub const BAD: Color32 = Color32::from_rgb(0xe0, 0x7a, 0x6a);
pub const LINK: Color32 = Color32::from_rgb(0x8f, 0xb4, 0xe0);

pub const COLUMN: f32 = 760.;

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn load(fonts: &mut FontDefinitions, name: &str, files: &[&str]) -> bool {
    let root = std::env::var_os("SystemRoot").unwrap_or_default();
    let found = files.iter().find_map(|file| {
        let path = if cfg!(windows) {
            std::path::Path::new(&root).join("Fonts").join(file)
        } else {
            file.into()
        };
        std::fs::read(path).ok()
    });
    let ok = found.is_some();
    if let Some(bytes) = found {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
    }
    ok
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let mac = "/System/Library/Fonts/Supplemental/";
    let (arial, arial_bold) = (format!("{mac}Arial.ttf"), format!("{mac}Arial Bold.ttf"));
    if load(&mut fonts, "text", &["segoeui.ttf", &arial]) {
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "text".into());
    }
    if load(&mut fonts, "code", &["CascadiaMono.ttf", "consola.ttf"]) {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "code".into());
    }
    let mut heavy = fonts.families[&FontFamily::Proportional].clone();
    if load(&mut fonts, "bold", &["seguisb.ttf", &arial_bold]) {
        heavy.insert(0, "bold".into());
    }
    fonts.families.insert(bold(), heavy);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(12.5)),
            (TextStyle::Body, FontId::proportional(15.)),
            (TextStyle::Button, FontId::proportional(14.)),
            (TextStyle::Monospace, FontId::monospace(13.5)),
            (TextStyle::Heading, FontId::new(20., bold())),
        ]
        .into();
        s.spacing.item_spacing = vec2(8., 8.);
        s.spacing.button_padding = vec2(12., 7.);
        s.spacing.interact_size.y = 30.;
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.spacing.scroll.floating_allocated_width = 0.;
        s.interaction.selectable_labels = true;
        s.animation_time = 0.2;
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BACK;
        v.window_fill = RAISED;
        v.window_stroke = Stroke::new(1_f32, LINE);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(12);
        v.extreme_bg_color = SIDE;
        v.faint_bg_color = RAISED;
        v.code_bg_color = RAISED;
        v.hyperlink_color = LINK;
        v.selection.bg_fill = Color32::from_rgb(0x4a, 0x5b, 0x70);
        v.selection.stroke = Stroke::new(1_f32, TEXT);
        v.override_text_color = None;
        for (w, fill, text) in [
            (&mut v.widgets.noninteractive, BACK, TEXT),
            (&mut v.widgets.inactive, RAISED, TEXT),
            (&mut v.widgets.hovered, HOVER, TEXT),
            (&mut v.widgets.active, HOVER, TEXT),
            (&mut v.widgets.open, HOVER, TEXT),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1_f32, text);
            w.corner_radius = CornerRadius::same(9);
            w.expansion = 0.;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, LINE);
    });
}

/// Тихая кнопка: фон появляется только под указателем.
pub fn quiet(ui: &mut Ui, text: impl Into<RichText>, hint: &str) -> Response {
    let response = ui
        .scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.spacing_mut().button_padding = vec2(8., 6.);
            ui.button(text.into().color(WEAK))
        })
        .inner;
    if hint.is_empty() { response } else { response.on_hover_text(hint) }
}

/// Один вариант из нескольких.
pub fn pill<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, name: &str) {
    let chosen = *current == value;
    let (fill, text) = if chosen { (TEXT, SIDE) } else { (RAISED, TEXT) };
    if ui.add(egui::Button::new(RichText::new(name).color(text)).fill(fill)).clicked() {
        *current = value;
    }
}

/// Главное действие экрана.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).color(SIDE).family(bold())).fill(TEXT))
}

pub fn second(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(text).fill(HOVER))
}

pub fn card() -> Frame {
    Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
}

pub fn title(text: &str, size: f32) -> RichText {
    RichText::new(text).family(bold()).size(size).color(TEXT)
}

pub fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(WEAK).size(13.5)
}

/// Колонка для чтения посередине окна.
pub fn column<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let width = COLUMN.min(ui.available_width() - 40.);
    let side = ((ui.available_width() - width) / 2.).max(0.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.set_width(width);
            content(ui)
        })
        .inner
    })
    .inner
}

/// Прокрутка внутри колонки. Колонка не знает своей высоты, поэтому без нижней
/// границы egui сжал бы содержимое до трёх строк.
pub fn scroll(name: &str, height: f32) -> egui::ScrollArea {
    egui::ScrollArea::vertical().id_salt(name).max_height(height).min_scrolled_height(height)
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4., color);
}

/// Стрелка раскрытия: поворачивается вместе с содержимым, от 0 до 1.
fn caret(ui: &mut Ui, openness: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10., 10.), egui::Sense::hover());
    let turn = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
    let points = [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)].map(|p| rect.center() + turn * p);
    ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.5_f32, WEAK)));
}

/// Строка, под которой по нажатию плавно раскрывается содержимое.
/// Возвращает новое состояние, если его только что поменяли.
pub fn unfold(
    ui: &mut Ui,
    name: &str,
    open: bool,
    header: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) -> Option<bool> {
    let id = ui.make_persistent_id(name);
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let openness = state.openness(ui.ctx());
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.;
            ui.set_max_width(ui.available_width() - 18.);
            header(ui);
            caret(ui, openness);
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let clicked = response.clicked();
    if clicked {
        state.toggle(ui);
    }
    state.show_body_unindented(ui, |ui| {
        ui.multiply_opacity(openness);
        body(ui);
    });
    clicked.then(|| state.is_open())
}

/// Три точки, по которым бежит волна. Кадров меньше, чем у обычного кружка:
/// видеокарта в это время занята моделью.
pub fn busy(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(20., 14.), egui::Sense::hover());
    let time = ui.input(|i| i.time);
    for i in 0..3 {
        let wave = (time * 5. - f64::from(i) * 0.9).sin() as f32 * 0.5 + 0.5;
        let at = egui::pos2(rect.left() + 3. + 7. * i as f32, rect.center().y);
        ui.painter().circle_filled(at, 2.2, WEAK.gamma_multiply(0.35 + 0.65 * wave));
    }
    ui.ctx().request_repaint_after(Duration::from_millis(66));
}

/// Подпись, которая не мешает нажимать на строку целиком.
pub fn caption(ui: &mut Ui, text: RichText) {
    ui.add(egui::Label::new(text).truncate().selectable(false));
}
