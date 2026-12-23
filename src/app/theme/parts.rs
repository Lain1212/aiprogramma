use super::{bold, c, weak};
use egui::{
    Button, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Margin, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, TextStyle, TextWrapMode, Ui, WidgetInfo, WidgetText,
    WidgetType, emath::easing, epaint::RectShape, pos2, vec2,
};
use egui_phosphor::regular as icon;

const QUICK: f32 = 0.11;
const GLIDE: f32 = 0.18;
const KNOB: egui::Vec2 = vec2(38., 22.);

pub fn blend(from: Color32, to: Color32, part: f32) -> Color32 {
    from.lerp_to_gamma(to, part)
}

/// Насколько элемент подсвечен: 0 — покой, 1 — указатель сверху, больше — нажат.
// Цвет нужен до отрисовки, поэтому ответ берётся с прошлого кадра.
pub fn heat(ui: &Ui, id: Id) -> f32 {
    let last = ui.ctx().read_response(id).filter(Response::enabled);
    let over = last.as_ref().is_some_and(|r| r.hovered() || r.has_focus());
    let down = last.is_some_and(|r| r.is_pointer_button_down_on());
    let over = ui.ctx().animate_bool_with_time(id.with("over"), over, QUICK);
    let down = ui.ctx().animate_bool_with_time(id.with("down"), down, QUICK / 2.);
    over + down * 0.6
}

fn press(ui: &mut Ui, button: Button<'_>, calm: Color32, lit: Color32) -> Response {
    let fill = blend(calm, lit, heat(ui, ui.next_auto_id()));
    ui.add(button.fill(fill)).on_hover_cursor(CursorIcon::PointingHand)
}

fn hinted(response: Response, hint: &str) -> Response {
    if hint.is_empty() { response } else { response.on_hover_text(hint) }
}

pub fn ghost(ui: &mut Ui, text: impl Into<WidgetText>, hint: &str) -> Response {
    let button = Button::new(text.into());
    let response = ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(8., 6.);
        press(ui, button, Color32::TRANSPARENT, c().hover)
    });
    hinted(response.inner, hint)
}

pub fn quiet(ui: &mut Ui, text: impl Into<RichText>, hint: &str) -> Response {
    let text = text.into();
    let response = ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(8., 6.);
        let color = blend(c().weak, c().text, heat(ui, ui.next_auto_id()).min(1.));
        press(ui, Button::new(text.color(color)), Color32::TRANSPARENT, c().hover)
    });
    hinted(response.inner, hint)
}

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    let button = Button::new(RichText::new(text).color(c().on_accent).family(bold()));
    press(ui, button, c().accent, blend(c().accent, c().on_accent, 0.14))
}

pub fn second(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
    press(ui, Button::new(text.into()), c().hover, blend(c().hover, c().text, 0.13))
}

pub fn check(ui: &mut Ui, on: &mut bool, name: String, hint: &str) {
    let lit = ui.ctx().animate_bool_with_time(ui.next_auto_id().with("on"), *on, QUICK);
    let over = heat(ui, ui.next_auto_id()).min(1.);
    let text = RichText::new(name).color(blend(c().weak, c().text, lit.max(over)));
    let calm = blend(Color32::TRANSPARENT, c().hover, lit);
    if press(ui, Button::new(text), calm, c().hover).on_hover_text(hint).clicked() {
        *on = !*on;
    }
}

/// Варианты в один ряд. Подложка переезжает к выбранному.
pub fn pills<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(T, &str)]) {
    let tray = Frame::new().fill(c().side).corner_radius(CornerRadius::same(11));
    tray.inner_margin(Margin::same(3)).show(ui, |ui| choose(ui, current, options, c().thumb));
}

pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(T, &str)]) {
    choose(ui, current, options, c().hover);
}

fn choose<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(T, &str)], fill: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(2., 2.);
        // У соседних рядов общий ui.id(): с ним они тянули бы одну подложку каждый к себе.
        let (id, corner) = (ui.unique_id().with("thumb"), ui.min_rect().min);
        let thumb = ui.painter().add(Shape::Noop);
        let (before, mut spot) = (*current, None);
        for (value, name) in options {
            let chosen = before == *value;
            let over = if chosen { 1. } else { heat(ui, ui.next_auto_id()).min(1.) };
            let text = RichText::new(*name).color(blend(c().weak, c().text, over));
            let lit = if chosen { Color32::TRANSPARENT } else { c().hover.gamma_multiply(0.55) };
            let response = press(ui, Button::new(text), Color32::TRANSPARENT, lit);
            if response.clicked() {
                *current = *value;
            }
            if chosen {
                spot = Some(response.rect);
            }
        }
        let Some(spot) = spot else { return };
        let glide = |side: &str, to: f32| ui.ctx().animate_value_with_time(id.with(side), to, GLIDE);
        let from = corner + vec2(glide("x", spot.left() - corner.x), glide("y", spot.top() - corner.y));
        let size = vec2(glide("w", spot.width()), glide("h", spot.height()));
        let shape = RectShape::filled(Rect::from_min_size(from, size), CornerRadius::same(8), fill);
        ui.painter().set(thumb, shape);
    });
}

pub fn item(ui: &mut Ui, mark: &str, name: &str, about: &str, chosen: bool) -> bool {
    entry(ui, mark, name, about, chosen, c().text)
}

pub fn danger(ui: &mut Ui, mark: &str, name: &str) -> bool {
    entry(ui, mark, name, "", false, c().bad)
}

fn entry(ui: &mut Ui, mark: &str, name: &str, about: &str, chosen: bool, color: Color32) -> bool {
    let indent = if mark.is_empty() { 12. } else { 36. };
    let width = ui.available_width();
    let room = (width - indent - if chosen { 34. } else { 10. }).max(40.);
    let lay = |text: &str, size: f32, color: Color32, wrap: TextWrapMode| {
        let text = WidgetText::from(RichText::new(text).size(size).color(color));
        text.into_galley(ui, Some(wrap), room, TextStyle::Body)
    };
    let title = lay(name, 14., color, TextWrapMode::Truncate);
    let about = (!about.is_empty()).then(|| lay(about, 12.5, c().weak, TextWrapMode::Wrap));
    let height = title.size().y + about.as_ref().map_or(0., |about| about.size().y + 2.);
    let size = vec2(width, (height + 14.).max(34.));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let calm = if chosen { c().hover } else { Color32::TRANSPARENT };
    let fill = blend(calm, blend(c().hover, c().text, 0.04), heat(ui, response.id));
    let paint = ui.painter();
    paint.rect_filled(rect, CornerRadius::same(8), fill);
    let (left, top) = (rect.left() + indent, rect.center().y - height / 2.);
    let line = top + title.size().y / 2.;
    let middle = egui::Align2::CENTER_CENTER;
    paint.text(pos2(rect.left() + 19., line), middle, mark, FontId::proportional(16.), color);
    let below = top + title.size().y + 2.;
    paint.galley(pos2(left, top), title, color);
    if let Some(about) = about {
        paint.galley(pos2(left, below), about, c().weak);
    }
    if chosen {
        let at = pos2(rect.right() - 18., rect.center().y);
        paint.text(at, middle, icon::CHECK, FontId::proportional(15.), c().text);
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Кнопка «Скопировать». После нажатия значок на секунду сменяется галочкой.
pub fn copy(ui: &mut Ui, hint: &str) -> bool {
    const SHOWN: f32 = 1.4;
    const TURN: f32 = 0.22;
    let (rect, response) = ui.allocate_exact_size(vec2(30., 28.), Sense::click());
    let id = response.id.with("copied");
    let now = ui.input(|i| i.time);
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let since = ui.data(|d| d.get_temp::<f64>(id)).map_or(SHOWN, |at| (now - at) as f32);
    let part = heat(ui, response.id);
    ui.painter().rect_filled(rect, CornerRadius::same(8), blend(Color32::TRANSPARENT, c().hover, part));
    let done = (since / TURN).min(1.) * ((SHOWN - since) / TURN).clamp(0., 1.);
    let color = blend(c().weak, c().text, part.min(1.)).gamma_multiply(1. - done);
    let font = FontId::proportional(14.);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon::COPY, font, color);
    if done > 0. {
        tick(ui, rect.center(), easing::cubic_out(done));
    }
    if since < SHOWN {
        ui.ctx().request_repaint();
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let hint = if since < SHOWN { "Скопировано" } else { hint };
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint).clicked()
}

fn tick(ui: &Ui, center: Pos2, part: f32) {
    const BEND: f32 = 0.35;
    let [start, low, end] = [vec2(-5., 0.5), vec2(-1.5, 4.), vec2(5.2, -3.8)].map(|p| center + p);
    let mut points = vec![start, start.lerp(low, (part / BEND).min(1.))];
    if part > BEND {
        points.push(low.lerp(end, (part - BEND) / (1. - BEND)));
    }
    ui.painter().add(Shape::line(points, Stroke::new(1.8_f32, c().good)));
}

pub fn notes(ui: &mut Ui, name: &str, height: f32, text: &mut String, hint: &str) {
    Frame::new().fill(c().side).corner_radius(10).inner_margin(12).show(ui, |ui| {
        super::scroll(name, height).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .desired_rows(4)
                    .hint_text(RichText::new(hint).color(c().weak)),
            );
        });
    });
}

pub fn progress(ui: &mut Ui, name: &str, part: f32, width: f32) {
    let size = vec2(width.min(ui.available_width()), 6.);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let part = ui.ctx().animate_value_with_time(ui.id().with(name), part.clamp(0., 1.), 0.4);
    let done = rect.with_max_x(rect.left() + (rect.width() * part).max(6.));
    ui.painter().rect_filled(rect, CornerRadius::same(3), c().hover);
    ui.painter().rect_filled(done, CornerRadius::same(3), c().good);
}

// Подсветка строки шире текста, поэтому рисуется под ним задним числом.
fn glow(ui: &Ui, under: egui::layers::ShapeIdx, response: &Response, wider: egui::Vec2) {
    let fill = c().hover.gamma_multiply(0.45 * heat(ui, response.id));
    let rect = response.rect.expand2(wider);
    ui.painter().set(under, RectShape::filled(rect, CornerRadius::same(8), fill));
}

pub fn switch(ui: &mut Ui, on: &mut bool, name: &str, about: &str) -> bool {
    let under = ui.painter().add(Shape::Noop);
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
            knob(ui, *on, name, Sense::hover());
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    glow(ui, under, &response, vec2(10., 5.));
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let state = *on;
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, state, name));
    response.changed()
}

fn knob(ui: &mut Ui, on: bool, name: &str, sense: Sense) -> Response {
    let (rect, response) = ui.allocate_exact_size(KNOB, sense);
    let part = ui.ctx().animate_bool(ui.id().with(name), on);
    let calm = blend(c().hover, c().text, 0.08 * heat(ui, response.id));
    ui.painter().rect_filled(rect, CornerRadius::same(11), blend(calm, c().accent, part));
    let x = egui::lerp(rect.left() + 11. ..=rect.right() - 11., part);
    let fill = blend(c().weak, c().on_accent, part);
    ui.painter().circle_filled(pos2(x, rect.center().y), 8., fill);
    response
}

pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let response = knob(ui, *on, name, Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let state = *on;
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, state, name));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn caret(ui: &mut Ui, openness: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10., 10.), Sense::hover());
    let turn = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
    let points = [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)].map(|p| rect.center() + turn * p);
    ui.painter().add(Shape::line(points.to_vec(), Stroke::new(1.5_f32, c().weak)));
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
    let under = ui.painter().add(Shape::Noop);
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.;
            ui.set_max_width(ui.available_width() - 18.);
            header(ui);
            caret(ui, openness);
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    glow(ui, under, &response, vec2(8., 2.));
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

/// Окошко поверх приложения.
pub fn window<T>(
    ctx: &egui::Context,
    name: &str,
    width: f32,
    body: impl FnOnce(&mut Ui) -> T,
) -> egui::ModalResponse<T> {
    let frame = Frame::popup(&ctx.style()).inner_margin(20).corner_radius(14);
    egui::Modal::new(Id::new(name)).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        body(ui)
    })
}

/// Вопрос перед тем, что нельзя вернуть.
pub fn sure(ctx: &egui::Context, title: &str, about: &str, yes: &str) -> Option<bool> {
    let mut answer = None;
    let modal = window(ctx, "sure", 340., |ui| {
        ui.label(super::title(title, 17.));
        ui.label(weak(about));
        ui.add_space(8.);
        ui.horizontal(|ui| {
            if second(ui, RichText::new(yes).color(c().bad)).clicked() {
                answer = Some(true);
            }
            if second(ui, "Отмена").clicked() {
                answer = Some(false);
            }
        });
    });
    answer.or(modal.should_close().then_some(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_pills_do_not_fight_over_one_thumb() {
        let ctx = egui::Context::default();
        let (mut first, mut second) = (0, 2);
        let options = [(0, "Да"), (1, "Возможно"), (2, "Ни в коем случае")];
        let mut wait = std::time::Duration::ZERO;
        for frame in 0..60 {
            let time = Some(f64::from(frame) / 60.);
            let output = ctx.run(egui::RawInput { time, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    pills(ui, &mut first, &options);
                    pills(ui, &mut second, &options);
                });
            });
            wait = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        assert!(wait > std::time::Duration::from_secs(1), "подложка всё ещё едет");
    }
}
