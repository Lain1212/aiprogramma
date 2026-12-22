//! Цвета, шрифты и мелкие элементы интерфейса.
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Response,
    RichText, Stroke, TextStyle, Ui, vec2,
};
use crate::storage::Look;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

/// Цвета одного оформления.
pub struct Palette {
    pub back: Color32,
    pub side: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub link: Color32,
    /// Фон выделенного текста.
    mark: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// В том же порядке, что и `Look`.
static PALETTES: [Palette; 4] = [
    // Графит
    Palette {
        back: rgb(0x1f1f1e),
        side: rgb(0x181817),
        raised: rgb(0x2b2b29),
        hover: rgb(0x363633),
        line: rgb(0x3a3a37),
        text: rgb(0xe2e0d9),
        weak: rgb(0xa3a199),
        good: rgb(0x7fb88a),
        warn: rgb(0xe0a35c),
        bad: rgb(0xe07a6a),
        link: rgb(0x8fb4e0),
        mark: rgb(0x4a5b70),
    },
    // Чёрная
    Palette {
        back: rgb(0x0c0c0c),
        side: rgb(0x000000),
        raised: rgb(0x1b1b1b),
        hover: rgb(0x282828),
        line: rgb(0x2e2e2e),
        text: rgb(0xe6e6e6),
        weak: rgb(0x9d9d9d),
        good: rgb(0x7fb88a),
        warn: rgb(0xe0a35c),
        bad: rgb(0xe07a6a),
        link: rgb(0x8fb4e0),
        mark: rgb(0x3f5268),
    },
    // Полночь
    Palette {
        back: rgb(0x171b26),
        side: rgb(0x10131c),
        raised: rgb(0x222838),
        hover: rgb(0x2e364a),
        line: rgb(0x353f55),
        text: rgb(0xdee4f0),
        weak: rgb(0x98a3b8),
        good: rgb(0x7fc2a0),
        warn: rgb(0xe3b06a),
        bad: rgb(0xea8080),
        link: rgb(0x8db8f5),
        mark: rgb(0x3d5580),
    },
    // Светлая
    Palette {
        back: rgb(0xfcfbf8),
        side: rgb(0xf2f0ea),
        raised: rgb(0xebe8e0),
        hover: rgb(0xdfdbd0),
        line: rgb(0xd5d1c5),
        text: rgb(0x2a2926),
        weak: rgb(0x6b6860),
        good: rgb(0x2f7d46),
        warn: rgb(0x9a5f0c),
        bad: rgb(0xb8412c),
        link: rgb(0x245fae),
        mark: rgb(0xb7d1f3),
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Цвета выбранного оформления.
pub fn c() -> &'static Palette {
    &PALETTES[CURRENT.load(Ordering::Relaxed)]
}

pub fn palette(look: Look) -> &'static Palette {
    &PALETTES[look as usize]
}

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
}

/// Включает цвета и отступы. Рамку окна Windows красит в тот же тон.
pub fn apply(ctx: &egui::Context, look: Look) {
    CURRENT.store(look as usize, Ordering::Relaxed);
    let light = look == Look::Light;
    let (theme, frame) = if light {
        (egui::Theme::Light, egui::SystemTheme::Light)
    } else {
        (egui::Theme::Dark, egui::SystemTheme::Dark)
    };
    ctx.set_theme(theme);
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(frame));
    ctx.all_styles_mut(|s| {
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
        *v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
        v.panel_fill = c().back;
        v.window_fill = c().raised;
        v.window_stroke = Stroke::new(1_f32, c().line);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(12);
        v.extreme_bg_color = c().side;
        v.faint_bg_color = c().raised;
        v.code_bg_color = c().raised;
        v.hyperlink_color = c().link;
        v.selection.bg_fill = c().mark;
        v.selection.stroke = Stroke::new(1_f32, c().text);
        v.override_text_color = None;
        for (w, fill, text) in [
            (&mut v.widgets.noninteractive, c().back, c().text),
            (&mut v.widgets.inactive, c().raised, c().text),
            (&mut v.widgets.hovered, c().hover, c().text),
            (&mut v.widgets.active, c().hover, c().text),
            (&mut v.widgets.open, c().hover, c().text),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1_f32, text);
            w.corner_radius = CornerRadius::same(9);
            w.expansion = 0.;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, c().line);
    });
}

/// Тихая кнопка: фон появляется только под указателем.
pub fn quiet(ui: &mut Ui, text: impl Into<RichText>, hint: &str) -> Response {
    let response = ui
        .scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.spacing_mut().button_padding = vec2(8., 6.);
            ui.button(text.into().color(c().weak))
        })
        .inner;
    if hint.is_empty() { response } else { response.on_hover_text(hint) }
}

/// Один вариант из нескольких.
pub fn pill<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, name: &str) {
    let chosen = *current == value;
    let (fill, text) = if chosen { (c().text, c().side) } else { (c().raised, c().text) };
    if ui.add(egui::Button::new(RichText::new(name).color(text)).fill(fill)).clicked() {
        *current = value;
    }
}

/// Переключатель с пояснением слева.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str, about: &str) -> bool {
    let mut response = ui
        .horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                ui.set_width(ui.available_width() - 60.);
                ui.add(egui::Label::new(name).wrap().selectable(false));
                if !about.is_empty() {
                    ui.add(egui::Label::new(weak(about)).wrap().selectable(false));
                }
            });
            let (rect, _) = ui.allocate_exact_size(vec2(38., 22.), egui::Sense::hover());
            let part = ui.ctx().animate_bool(ui.id().with(name), *on);
            let mix = |from: Color32, to: Color32| from.lerp_to_gamma(to, part);
            ui.painter().rect_filled(rect, CornerRadius::same(11), mix(c().hover, c().good));
            let x = egui::lerp(rect.left() + 11. ..=rect.right() - 11., part);
            ui.painter().circle_filled(egui::pos2(x, rect.center().y), 8., mix(c().weak, c().back));
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let state = *on;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, state, name)
    });
    response.changed()
}

/// Главное действие экрана.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).color(c().side).family(bold())).fill(c().text))
}

pub fn second(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(text).fill(c().hover))
}

pub fn card() -> Frame {
    Frame::new()
        .fill(c().raised)
        .stroke(Stroke::new(1_f32, c().line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
}

pub fn title(text: &str, size: f32) -> RichText {
    RichText::new(text).family(bold()).size(size).color(c().text)
}

pub fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(c().weak).size(13.5)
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
    ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.5_f32, c().weak)));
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
        ui.painter().circle_filled(at, 2.2, c().weak.gamma_multiply(0.35 + 0.65 * wave));
    }
    ui.ctx().request_repaint_after(Duration::from_millis(66));
}

/// Подпись, которая не мешает нажимать на строку целиком.
pub fn caption(ui: &mut Ui, text: RichText) {
    ui.add(egui::Label::new(text).truncate().selectable(false));
}
