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

pub struct Palette {
    pub back: Color32,
    pub side: Color32,
    pub raised: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub link: Color32,
    pub serif: bool,
    selection: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static PALETTES: [Palette; 4] = [CLAUDE, CODEX, MIDNIGHT, LIGHT];

const CLAUDE: Palette = Palette {
    back: rgb(0x262624),
    side: rgb(0x1f1e1d),
    raised: rgb(0x30302e),
    field: rgb(0x30302e),
    hover: rgb(0x3b3a37),
    line: rgb(0x43423e),
    text: rgb(0xf0eee6),
    weak: rgb(0xaaa79c),
    accent: rgb(0xc96442),
    on_accent: rgb(0xffffff),
    good: rgb(0x86bd8f),
    warn: rgb(0xe0a35c),
    bad: rgb(0xe88571),
    link: rgb(0x8fb4e0),
    serif: true,
    selection: rgb(0x4a5b70),
};

const CODEX: Palette = Palette {
    back: rgb(0x181818),
    side: rgb(0x202020),
    raised: rgb(0x2b2b2b),
    field: rgb(0x282828),
    hover: rgb(0x353535),
    line: rgb(0x383838),
    text: rgb(0xededed),
    weak: rgb(0xa0a0a0),
    accent: rgb(0xf2f2f2),
    on_accent: rgb(0x181818),
    good: rgb(0x5fc27e),
    warn: rgb(0xe3a857),
    bad: rgb(0xf0806f),
    link: rgb(0x7ab7ff),
    serif: false,
    selection: rgb(0x3f5268),
};

const MIDNIGHT: Palette = Palette {
    back: rgb(0x171b26),
    side: rgb(0x10131c),
    raised: rgb(0x222838),
    field: rgb(0x1e2433),
    hover: rgb(0x2e364a),
    line: rgb(0x353f55),
    text: rgb(0xdee4f0),
    weak: rgb(0x9ba6bb),
    accent: rgb(0x8aabf7),
    on_accent: rgb(0x10131c),
    good: rgb(0x7fc2a0),
    warn: rgb(0xe3b06a),
    bad: rgb(0xea8080),
    link: rgb(0x8db8f5),
    serif: false,
    selection: rgb(0x3d5580),
};

const LIGHT: Palette = Palette {
    back: rgb(0xfaf9f5),
    side: rgb(0xf2f0e8),
    raised: rgb(0xeeebe1),
    field: rgb(0xffffff),
    hover: rgb(0xe3dfd2),
    line: rgb(0xd9d5c8),
    text: rgb(0x262521),
    weak: rgb(0x6b6860),
    accent: rgb(0xc15f3c),
    on_accent: rgb(0xffffff),
    good: rgb(0x2f7d46),
    warn: rgb(0x9a5f0c),
    bad: rgb(0xb8412c),
    link: rgb(0x245fae),
    serif: true,
    selection: rgb(0xb7d1f3),
};

static CURRENT: AtomicUsize = AtomicUsize::new(0);

pub fn c() -> &'static Palette {
    &PALETTES[CURRENT.load(Ordering::Relaxed)]
}

pub fn palette(look: Look) -> &'static Palette {
    &PALETTES[look as usize]
}

pub const COLUMN: f32 = 760.;
const KNOB: egui::Vec2 = vec2(38., 22.);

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
    let [arial, arial_bold, georgia] =
        ["Arial", "Arial Bold", "Georgia"].map(|name| format!("{mac}{name}.ttf"));
    if load(&mut fonts, "text", &["segoeui.ttf", &arial]) {
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "text".into());
    }
    if load(&mut fonts, "code", &["consola.ttf", "CascadiaMono.ttf"]) {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "code".into());
    }
    let mut heavy = fonts.families[&FontFamily::Proportional].clone();
    if load(&mut fonts, "bold", &["seguisb.ttf", &arial_bold]) {
        heavy.insert(0, "bold".into());
    }
    let mut serif = fonts.families[&FontFamily::Proportional].clone();
    if load(&mut fonts, "serif", &["georgia.ttf", &georgia]) {
        serif.insert(0, "serif".into());
    }
    fonts.families.insert(bold(), heavy);
    fonts.families.insert(FontFamily::Name("serif".into()), serif);
    ctx.set_fonts(fonts);
}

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
        v.extreme_bg_color = c().field;
        v.faint_bg_color = c().raised;
        v.code_bg_color = c().raised;
        v.hyperlink_color = c().link;
        v.selection.bg_fill = c().selection;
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
            w.corner_radius = CornerRadius::same(8);
            w.expansion = 0.;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, c().line);
    });
}

pub fn ghost(ui: &mut Ui, text: impl Into<egui::WidgetText>, hint: &str) -> Response {
    let response = ui
        .scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.spacing_mut().button_padding = vec2(8., 6.);
            ui.button(text)
        })
        .inner;
    if hint.is_empty() { response } else { response.on_hover_text(hint) }
}

pub fn quiet(ui: &mut Ui, text: impl Into<RichText>, hint: &str) -> Response {
    ghost(ui, text.into().color(c().weak), hint)
}

pub fn pill<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, name: &str) {
    let chosen = *current == value;
    let (fill, edge, text) = if chosen {
        (c().hover, c().weak.gamma_multiply(0.6), c().text)
    } else {
        (Color32::TRANSPARENT, c().line, c().weak)
    };
    let button = egui::Button::new(RichText::new(name).color(text)).fill(fill);
    if ui.add(button.stroke(Stroke::new(1_f32, edge))).clicked() {
        *current = value;
    }
}

pub fn switch(ui: &mut Ui, on: &mut bool, name: &str, about: &str) -> bool {
    let mut response = ui
        .horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                ui.set_width(ui.available_width() - KNOB.x - ui.spacing().item_spacing.x);
                ui.add(egui::Label::new(name).wrap().selectable(false));
                if !about.is_empty() {
                    ui.add(egui::Label::new(weak(about)).wrap().selectable(false));
                }
            });
            knob(ui, *on, name, egui::Sense::hover());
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

fn knob(ui: &mut Ui, on: bool, name: &str, sense: egui::Sense) -> Response {
    let (rect, response) = ui.allocate_exact_size(KNOB, sense);
    let part = ui.ctx().animate_bool(ui.id().with(name), on);
    let mix = |from: Color32, to: Color32| from.lerp_to_gamma(to, part);
    ui.painter().rect_filled(rect, CornerRadius::same(11), mix(c().hover, c().accent));
    let x = egui::lerp(rect.left() + 11. ..=rect.right() - 11., part);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 8., mix(c().weak, c().on_accent));
    response
}

pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let response = knob(ui, *on, name, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let state = *on;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, state, name)
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    let text = RichText::new(text).color(c().on_accent).family(bold());
    ui.add(egui::Button::new(text).fill(c().accent))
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

pub fn headline(text: &str, size: f32) -> RichText {
    if c().serif {
        RichText::new(text).family(FontFamily::Name("serif".into())).size(size).color(c().text)
    } else {
        title(text, size)
    }
}

pub fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(c().weak).size(13.5)
}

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

// Колонка не знает своей высоты: без нижней границы egui сожмёт содержимое до трёх строк.
pub fn scroll(name: &str, height: f32) -> egui::ScrollArea {
    egui::ScrollArea::vertical().id_salt(name).max_height(height).min_scrolled_height(height)
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4., color);
}

fn caret(ui: &mut Ui, openness: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10., 10.), egui::Sense::hover());
    let turn = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
    let points = [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)].map(|p| rect.center() + turn * p);
    ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.5_f32, c().weak)));
}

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

pub fn caption(ui: &mut Ui, text: RichText) {
    ui.add(egui::Label::new(text).truncate().selectable(false));
}
