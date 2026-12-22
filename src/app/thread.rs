//! Переписка: сообщения, действия помощника, вопросы пользователю.
use super::{App, theme};
use crate::{
    agent::{Decision, Helper, Question, Stage, State, tools},
    platform,
    storage::{ChatMessage, Mode, Outcome, Role, ToolCall},
};
use egui::{
    Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, vec2,
};
use egui_phosphor::regular as icon;

enum Act {
    Retry,
    Edit(usize),
    /// Рассуждения раскрыли или скрыли.
    Thinking(bool),
    Decide(Decision),
}

impl App {
    pub(super) fn chat_page(&mut self, ctx: &egui::Context) {
        self.header(ctx);
        self.composer(ctx);
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            if self.current.messages.is_empty() {
                self.welcome(ui);
            } else {
                self.messages(ui);
            }
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        ui.add_space(ui.available_height() * 0.36);
        ui.vertical_centered(|ui| {
            if self.settings.model_path.is_empty() {
                ui.label(theme::title("Осталось выбрать модель", 26.));
                ui.label(theme::weak("Она скачается один раз и будет работать без интернета."));
                ui.add_space(10.);
                if theme::primary(ui, "Выбрать модель").clicked() {
                    self.page = super::Page::Models;
                }
            } else {
                ui.label(theme::title("Чем помочь?", 26.));
                ui.add_space(10.);
                self.ideas(ui);
            }
        });
    }

    /// С чего можно начать. Нажатие только вписывает текст, его можно поправить.
    fn ideas(&mut self, ui: &mut Ui) {
        let computer = self.settings.mode != Mode::Chat;
        let ideas = [
            (computer, icon::FOLDER_OPEN, "Разобрать «Загрузки»", "Посмотри, что лежит в папке «Загрузки», и предложи, как всё разложить. Пока ничего не трогай."),
            (computer, icon::GAUGE, "Почему тормозит компьютер", "Проверь, что сейчас сильнее всего нагружает компьютер: процессор, память и диск. Объясни простыми словами и скажи, что можно закрыть."),
            (self.settings.web, icon::GLOBE, "Узнать свежие новости", "Найди главные новости про нейросети за последнюю неделю и коротко перескажи со ссылками."),
            (self.settings.web && self.settings.helpers > 1, icon::USERS_THREE, "Сравнить с помощниками", "Раздай помощникам и сравни три бесплатные программы для монтажа видео: возможности, требования к компьютеру, минусы."),
            (true, icon::PENCIL_SIMPLE, "Написать текст", "Помоги написать вежливое письмо: "),
            (true, icon::LIGHTBULB, "Объяснить просто", "Объясни простыми словами, как работает "),
        ];
        let shown: Vec<_> = ideas.into_iter().filter(|idea| idea.0).take(4).collect();
        let width = 250_f32.min((ui.available_width() - 60.) / 2.);
        let side = (ui.available_width() - width * 2. - 10.) / 2.;
        for pair in shown.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.;
                ui.add_space(side);
                for (_, mark, name, text) in pair {
                    let label = RichText::new(format!("{mark}  {name}")).size(14.);
                    let button = egui::Button::new(label).truncate().corner_radius(12).right_text("");
                    if ui.add_sized([width, 44.], button).clicked() {
                        self.input = (*text).to_owned();
                        self.focus = true;
                    }
                }
            });
        }
    }

    fn messages(&mut self, ui: &mut Ui) {
        let mut act = None;
        let id = self.current.id.clone();
        let down = std::mem::take(&mut self.to_bottom);
        let area = ScrollArea::vertical()
            .id_salt(&id)
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.add_space(18.);
                theme::column(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    let count = self.current.messages.len();
                    for index in 0..count {
                        self.sized(ui, index, count, &mut act);
                    }
                    if self.working_here() {
                        self.activity(ui, &mut act);
                    }
                });
                ui.add_space(24.);
                if down {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        let below = area.content_size.y - area.state.offset.y - area.inner_rect.height();
        if below > 240. {
            let at = area.inner_rect.center_bottom() - vec2(0., 26.);
            let rect = egui::Rect::from_center_size(at, vec2(34., 34.));
            let response = ui.interact(rect, ui.id().with("down"), Sense::click());
            let fill = if response.hovered() { theme::c().hover } else { theme::c().raised };
            ui.painter().circle(at, 17., fill, Stroke::new(1_f32, theme::c().line));
            let font = egui::FontId::proportional(16.);
            ui.painter().text(at, egui::Align2::CENTER_CENTER, icon::ARROW_DOWN, font, theme::c().text);
            if response.on_hover_text("К последнему сообщению").clicked() {
                self.to_bottom = true;
                ui.ctx().request_repaint();
            }
        }
        match act {
            Some(Act::Retry) => self.retry(),
            Some(Act::Edit(index)) => self.edit(index),
            Some(Act::Thinking(open)) => self.settings.show_thinking = open,
            Some(Act::Decide(decision)) => {
                self.with_agent(|a, chat, env| a.decide(chat, env, decision));
                self.dirty.get_or_insert_with(std::time::Instant::now);
            }
            None => (),
        }
    }

    /// Сообщения за пределами экрана не раскладываются заново: в длинном
    /// чате это экономит процессор на каждом слове ответа.
    fn sized(&mut self, ui: &mut Ui, index: usize, count: usize, act: &mut Option<Act>) {
        let width = ui.available_width();
        let top = ui.cursor().top();
        if index + 2 < count
            && let Some((w, h)) = self.heights.get(&index)
            && *w == width
        {
            let clip = ui.clip_rect();
            if top + h < clip.top() - 300. || top > clip.bottom() + 300. {
                ui.allocate_space(vec2(width, *h));
                return;
            }
        }
        let response = ui.scope(|ui| {
            ui.push_id(index, |ui| self.message(ui, index, count, act));
        });
        self.heights.insert(index, (width, response.response.rect.height()));
    }

    fn message(&mut self, ui: &mut Ui, index: usize, count: usize, act: &mut Option<Act>) {
        let message = &self.current.messages[index];
        match message.role {
            Role::User => self.user(ui, index, act),
            Role::Assistant => {
                let live = index + 1 == count && self.working_here();
                self.assistant(ui, index, index + 1 == count, live, act)
            }
            Role::Tool => self.tool(ui, index),
            Role::System => (),
        }
    }

    fn user(&mut self, ui: &mut Ui, index: usize, act: &mut Option<Act>) {
        let images = self.current.messages[index].images.clone();
        ui.add_space(14.);
        let top = ui.cursor().top();
        ui.with_layout(Layout::top_down(Align::Max), |ui| {
            for name in &images {
                self.picture(ui, name, vec2(320., 220.));
            }
            let text = &self.current.messages[index].content;
            if !text.is_empty() {
                // Пузырь по ширине текста, но не шире четырёх пятых колонки.
                let galley = egui::WidgetText::from(text.as_str()).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Wrap),
                    ui.available_width() * 0.8 - 28.,
                    egui::TextStyle::Body,
                );
                Frame::new()
                    .fill(theme::c().raised)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| ui.label(galley));
            }
            // Кнопки под сообщением видны, только пока на него наведён указатель.
            let row = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 28.));
            let zone = ui.max_rect().with_min_y(top).with_max_y(row.bottom());
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.), layout, |ui| {
                ui.set_min_height(28.);
                if !ui.rect_contains_pointer(zone) {
                    return;
                }
                ui.spacing_mut().item_spacing.x = 0.;
                if self.agent.idle() && theme::quiet(ui, icon::PENCIL_SIMPLE, "Изменить").clicked() {
                    *act = Some(Act::Edit(index));
                }
                let text = &self.current.messages[index].content;
                if !text.is_empty() && theme::quiet(ui, icon::COPY, "Скопировать").clicked() {
                    ui.ctx().copy_text(text.clone());
                }
            });
        });
    }

    fn assistant(
        &mut self,
        ui: &mut Ui,
        index: usize,
        last: bool,
        live: bool,
        act: &mut Option<Act>,
    ) {
        let message = &self.current.messages[index];
        if !message.thinking.is_empty() {
            let busy = live && message.content.is_empty() && !self.preparing();
            let open = last && self.settings.show_thinking;
            if let Some(open) = thoughts(ui, message, busy, open) {
                *act = Some(Act::Thinking(open));
            }
        }
        if !message.content.is_empty() {
            super::markdown::show(ui, &message.content);
        }
        if let Some(notice) = &message.notice {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::INFO).color(theme::c().warn));
                ui.label(theme::weak(notice));
            });
        }
        if !live && message.calls.is_empty() && (!message.content.is_empty() || last) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                if !message.content.is_empty()
                    && theme::quiet(ui, icon::COPY, "Скопировать").clicked()
                {
                    ui.ctx().copy_text(message.content.clone());
                }
                if last
                    && self.agent.idle()
                    && theme::quiet(ui, icon::ARROW_CLOCKWISE, "Ответить заново").clicked()
                {
                    *act = Some(Act::Retry);
                }
                if self.settings.stats && message.took > 0. {
                    ui.add_space(6.);
                    ui.label(theme::weak(pace(message.took, message.speed)).size(12.5))
                        .on_hover_text("Сколько заняла вся задача и как быстро писался ответ");
                }
            });
        }
    }

    fn call_of(&self, index: usize) -> Option<&ToolCall> {
        let id = &self.current.messages[index].tool.as_ref()?.call_id;
        self.current.messages[..index]
            .iter()
            .rev()
            .take(20)
            .flat_map(|m| &m.calls)
            .find(|c| c.id == *id)
    }

    fn tool(&mut self, ui: &mut Ui, index: usize) {
        let message: &ChatMessage = &self.current.messages[index];
        let Some(result) = &message.tool else { return };
        let (mark, color) = match result.outcome {
            Outcome::Ok => (icon::CHECK, theme::c().good),
            Outcome::Failed => (icon::WARNING, theme::c().warn),
            Outcome::Denied => (icon::PROHIBIT, theme::c().weak),
        };
        let images = message.images.clone();
        let call = self.call_of(index);
        let readable = call.and_then(|c| match c.name.as_str() {
            "web_search" | "open_page" => Some(icon::GLOBE),
            tools::HELPERS => Some(icon::USERS_THREE),
            _ => None,
        });
        let arguments = call.map(|c| pretty(&c.arguments));
        let content = message.content.clone();
        let title = result.title.clone();
        if let Some(mark) = readable.filter(|_| result.outcome == Outcome::Ok) {
            step(ui, mark, &title, theme::c().weak, |ui| {
                theme::scroll("page", 360.).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    super::markdown::show_quiet(ui, &content);
                });
            });
            return;
        }
        step(ui, mark, &title, color, |ui| {
            if let Some(text) = arguments.filter(|a| !a.is_empty()) {
                code(ui, "Запрос", &text);
            }
            for name in &images {
                self.picture(ui, name, vec2(560., 360.));
            }
            code(ui, "Результат", content.trim());
        });
    }

    pub(super) fn picture(&mut self, ui: &mut Ui, name: &str, max: egui::Vec2) {
        if !self.pictures.contains_key(name) {
            let decoded = self
                .store
                .image_path(name)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|bytes| image::load_from_memory(&bytes).ok());
            let Some(decoded) = decoded else {
                ui.label(theme::weak("Картинка не найдена"));
                return;
            };
            let rgba = decoded.thumbnail(1120, 1120).to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            let texture = ui.ctx().load_texture(name, pixels, egui::TextureOptions::LINEAR);
            self.pictures.insert(name.to_owned(), texture);
        }
        let mut opened = false;
        if let Some(texture) = self.pictures.get(name) {
            let image = egui::Image::new(texture)
                .fit_to_exact_size(fit(texture.size_vec2(), max))
                .corner_radius(CornerRadius::same(10));
            opened = ui.add(image.sense(Sense::click())).on_hover_text("Открыть").clicked();
        }
        if opened && let Some(path) = self.store.image_path(name) {
            self.report(|_| platform::open_picture(&path));
        }
    }

    /// Модель уже закончила рассуждать и пишет вызов инструмента.
    fn preparing(&self) -> bool {
        matches!(self.agent.state, State::Thinking { tool: Some(_), .. })
    }

    /// Чем помощник занят прямо сейчас.
    fn activity(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let started = self
            .current
            .messages
            .last()
            .is_some_and(|m| m.role == Role::Assistant && !(m.content.is_empty() && m.thinking.is_empty()));
        let text = match &self.agent.state {
            State::Idle => return,
            State::Asking(question) => return ask(ui, question, act),
            State::Waiting => match &self.agent.host.status {
                crate::host::Status::Loading(label, Some(part)) => {
                    format!("{label} · {:.0}%", part * 100.)
                }
                crate::host::Status::Loading(label, None) => label.clone(),
                _ => "Запускаю модель".into(),
            },
            State::Thinking { tool: Some(_), .. } => "Готовлю действие".into(),
            State::Thinking { reading: Some(part), .. } if *part < 0.98 => {
                format!("Читаю · {:.0}%", part * 100.)
            }
            State::Thinking { .. } if started => return,
            State::Thinking { .. } => "Думаю".into(),
            State::Working(title) => title.clone(),
        };
        ui.add_space(4.);
        if !self.agent.helpers().is_empty() {
            return helpers(ui, self.agent.helpers());
        }
        ui.horizontal(|ui| {
            theme::busy(ui);
            ui.label(theme::weak(text));
        });
        if self.agent.shortcut() {
            ui.label(theme::weak("Ctrl+Alt+F8 остановит управление из любой программы").size(12.));
        }
    }
}

fn fit(size: egui::Vec2, max: egui::Vec2) -> egui::Vec2 {
    size * (max.x / size.x).min(max.y / size.y).min(1.)
}

fn pretty(arguments: &str) -> String {
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(arguments) else {
        return arguments.to_owned();
    };
    fields
        .iter()
        .map(|(key, value)| match value.as_str() {
            Some(text) if text.contains('\n') => format!("{key}:\n{text}"),
            Some(text) => format!("{key}: {text}"),
            None => format!("{key}: {value}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Строка действия, под которой раскрываются подробности.
fn step(ui: &mut Ui, mark: &str, title: &str, color: egui::Color32, body: impl FnOnce(&mut Ui)) {
    let header = |ui: &mut Ui| {
        theme::caption(ui, RichText::new(mark).color(color).size(15.));
        theme::caption(ui, theme::weak(title).size(14.));
    };
    theme::unfold(ui, "step", false, header, |ui| {
        Frame::new()
            .stroke(Stroke::new(1_f32, theme::c().line))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui)
            });
    });
}

fn duration(seconds: f32) -> String {
    match seconds.round().max(1.) as u32 {
        s @ 0..60 => format!("{s} с"),
        s => format!("{} мин {} с", s / 60, s % 60),
    }
}

fn pace(took: f32, speed: f32) -> String {
    let mut text = duration(took);
    if speed > 0. {
        text.push_str(&format!(" · {speed:.0} ток/с"));
    }
    text
}

/// Помощники за работой: кто закончил, кто занят и чем.
fn helpers(ui: &mut Ui, helpers: &[Helper]) {
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.;
        for helper in helpers {
            ui.horizontal(|ui| {
                let (mark, color) = match helper.stage {
                    Stage::Done => (icon::CHECK, theme::c().good),
                    Stage::Failed => (icon::WARNING, theme::c().warn),
                    Stage::Working => (icon::ROBOT, theme::c().text),
                    Stage::Waiting => (icon::HOURGLASS, theme::c().weak),
                };
                theme::caption(ui, RichText::new(mark).color(color).size(15.));
                let bright = helper.stage == Stage::Working;
                let color = if bright { theme::c().text } else { theme::c().weak };
                let task = helper.task.split_whitespace().collect::<Vec<_>>().join(" ");
                theme::caption(ui, RichText::new(task).color(color).size(14.));
            });
            if helper.stage == Stage::Working {
                ui.horizontal(|ui| {
                    ui.add_space(23.);
                    theme::busy(ui);
                    theme::caption(ui, theme::weak(&helper.note).size(13.));
                });
            }
        }
    });
}

/// Рассуждения модели. Возвращает, раскрыты ли они, если это поменяли.
fn thoughts(ui: &mut Ui, message: &ChatMessage, busy: bool, open: bool) -> Option<bool> {
    let name = if busy { "Рассуждает" } else { "Рассуждения" };
    let title = match message.thought {
        seconds if seconds > 0. => format!("{name} · {}", duration(seconds)),
        _ => name.to_owned(),
    };
    let header = |ui: &mut Ui| {
        theme::caption(ui, RichText::new(icon::BRAIN).color(theme::c().weak).size(15.));
        theme::caption(ui, theme::weak(title).size(14.));
        if busy {
            theme::busy(ui);
        }
    };
    theme::unfold(ui, "thoughts", open, header, |ui| {
        let response = ui.horizontal(|ui| {
            ui.add_space(12.);
            ui.vertical(|ui| super::markdown::show_quiet(ui, message.thinking.trim()));
        });
        // Линия слева отделяет рассуждения от ответа.
        let rect = response.response.rect;
        let line = egui::Rect::from_min_size(rect.min + vec2(6., 0.), vec2(2., rect.height()));
        ui.painter().rect_filled(line, CornerRadius::same(1), theme::c().line);
        ui.add_space(6.);
    })
}

fn code(ui: &mut Ui, title: &str, text: &str) {
    ui.label(theme::weak(title).size(12.));
    theme::scroll(title, 260.).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).monospace().size(12.5));
    });
}

fn ask(ui: &mut Ui, question: &Question, act: &mut Option<Act>) {
    ui.add_space(8.);
    let border = if question.danger.is_some() { theme::c().bad } else { theme::c().line };
    theme::card().stroke(Stroke::new(1_f32, border)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(theme::title("Разрешить действие?", 16.));
        if let Some(why) = question.danger {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).color(theme::c().bad));
                ui.label(RichText::new(why).color(theme::c().bad));
            });
        }
        if !question.detail.contains(&question.title) {
            ui.label(&question.title);
        }
        if question.detail != question.title {
            Frame::new()
                .fill(theme::c().side)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    theme::scroll("detail", 220.).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&question.detail).monospace().size(12.5));
                    });
                });
        }
        ui.add_space(4.);
        ui.horizontal_wrapped(|ui| {
            if theme::primary(ui, "Разрешить").clicked() {
                *act = Some(Act::Decide(Decision::Once));
            }
            if question.danger.is_none() {
                let more = if question.window { "Разрешить в этом окне" } else { "До конца задачи" };
                if theme::second(ui, more).clicked() {
                    *act = Some(Act::Decide(Decision::More));
                }
            }
            if theme::second(ui, "Отклонить").clicked() {
                *act = Some(Act::Decide(Decision::Deny));
            }
        });
        ui.label(theme::weak("Или напишите ниже, как сделать иначе").size(12.5));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn duration_is_readable() {
        assert_eq!(super::duration(0.2), "1 с");
        assert_eq!(super::duration(59.4), "59 с");
        assert_eq!(super::duration(72.), "1 мин 12 с");
        assert_eq!((super::pace(8.2, 41.6).as_str(), super::pace(8., 0.).as_str()), ("8 с · 42 ток/с", "8 с"));
    }
}
