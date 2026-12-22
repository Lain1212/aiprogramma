//! Настройки. Всё уже настроено, сюда заходят, только если хочется иначе.
use super::{App, Kind, Tab, theme};
use crate::{
    paths, platform, presence,
    storage::{Level, Look, Tone},
    update,
};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Sense, Stroke, Ui, vec2};
use egui_phosphor::regular as icon;

fn section(ui: &mut Ui, title: &str, about: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(18.);
    ui.label(theme::title(title, 16.));
    if !about.is_empty() {
        ui.label(theme::weak(about));
    }
    ui.add_space(2.);
    body(ui);
}

fn pills<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(T, &str)]) {
    ui.horizontal_wrapped(|ui| {
        for (value, name) in options {
            theme::pill(ui, current, *value, name);
        }
    });
}

/// Многострочное поле. true — нажали «Сохранить».
fn note(ui: &mut Ui, name: &str, text: &mut String, stored: &str, hint: &str) -> bool {
    Frame::new().fill(theme::c().side).corner_radius(10).inner_margin(12).show(ui, |ui| {
        theme::scroll(name, 170.).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .desired_rows(4)
                    .hint_text(RichText::new(hint).color(theme::c().weak)),
            );
        });
    });
    let mut save = false;
    if stored != *text {
        ui.horizontal(|ui| {
            save = theme::primary(ui, "Сохранить").clicked();
            if ui.button("Отменить").clicked() {
                *text = stored.to_owned();
            }
        });
    }
    save
}

/// Образец оформления: окно в миниатюре.
fn sample(ui: &mut Ui, current: &mut Look, look: Look, name: &str) {
    let colors = theme::palette(look);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.;
        let (rect, response) = ui.allocate_exact_size(vec2(112., 72.), Sense::click());
        let paint = ui.painter();
        let chosen = *current == look;
        paint.rect_filled(rect, CornerRadius::same(10), colors.back);
        let left = egui::Rect::from_min_size(rect.min, vec2(30., rect.height()));
        paint.rect_filled(left, CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, colors.side);
        let bar = |x: f32, y: f32, width: f32, color: Color32| {
            let at = egui::Rect::from_min_size(rect.min + vec2(x, y), vec2(width, 7.));
            paint.rect_filled(at, CornerRadius::same(3), color);
        };
        bar(6., 10., 18., colors.raised);
        bar(6., 22., 14., colors.raised);
        bar(66., 11., 38., colors.raised);
        bar(40., 27., 56., colors.text);
        bar(40., 39., 42., colors.weak);
        bar(40., 54., 64., colors.raised);
        let edge = if chosen { theme::c().text } else { theme::c().line };
        let width = if chosen { 2_f32 } else { 1. };
        let stroke = Stroke::new(width, edge);
        paint.rect_stroke(rect, CornerRadius::same(10), stroke, egui::StrokeKind::Outside);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, chosen, name)
        });
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *current = look;
        }
        ui.label(theme::weak(name));
    });
}

impl App {
    pub(super) fn settings_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            ScrollArea::vertical().id_salt(self.tab as usize).auto_shrink(false).show(ui, |ui| {
                ui.add_space(34.);
                theme::column(ui, |ui| self.settings_body(ui));
                ui.add_space(40.);
            });
        });
    }

    fn settings_body(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Настройки", 26.));
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for (tab, mark, name) in [
                (Tab::Talk, icon::CHAT_TEXT, "Общение"),
                (Tab::Look, icon::PALETTE, "Вид"),
                (Tab::Model, icon::CPU, "Модель"),
                (Tab::Skills, icon::ROBOT, "Возможности"),
                (Tab::Program, icon::GEAR, "Приложение"),
            ] {
                let chosen = self.tab == tab;
                let color = if chosen { theme::c().text } else { theme::c().weak };
                let fill = if chosen { theme::c().raised } else { Color32::TRANSPARENT };
                let text = RichText::new(format!("{mark}  {name}")).color(color);
                if ui.add(egui::Button::new(text).fill(fill)).clicked() {
                    self.tab = tab;
                }
            }
        });
        if let Some(text) = &self.notice {
            ui.add_space(8.);
            ui.label(RichText::new(text).color(theme::c().bad));
        }
        let engine = (self.settings.context, self.settings.gentle);
        match self.tab {
            Tab::Talk => self.talk_tab(ui),
            Tab::Look => self.look_tab(ui),
            Tab::Model => self.model_tab(ui),
            Tab::Skills => self.skills_tab(ui),
            Tab::Program => self.program_tab(ui),
        }
        // С новыми настройками движок запустится при следующем сообщении.
        if engine != (self.settings.context, self.settings.gentle) && self.agent.host.running() {
            self.halt("Настройки модели изменились");
            self.agent.host.stop();
        }
    }

    fn talk_tab(&mut self, ui: &mut Ui) {
        section(ui, "Как отвечать", "", |ui| {
            pills(ui, &mut self.settings.tone, &[
                (Tone::Usual, "Обычно"),
                (Tone::Short, "Коротко"),
                (Tone::Detailed, "Подробно"),
                (Tone::Friendly, "По-дружески"),
            ]);
        });
        section(ui, "Пожелания", "Помощник учтёт их в каждом ответе.", |ui| {
            let hint = "Например: называй меня по имени, пиши код с комментариями на русском";
            if note(ui, "wishes", &mut self.wishes, &self.settings.wishes, hint) {
                self.settings.wishes = self.wishes.clone();
            }
        });
        section(ui, "Память", "Что помощник помнит о вас во всех чатах. Он дополняет её сам, когда вы просите запомнить.", |ui| {
            let stored = self.store.read_memory();
            if note(ui, "memory", &mut self.memory, &stored, "Пока пусто") {
                self.report(|app| app.store.save_memory(&app.memory));
                self.agent.forget_instructions();
            }
        });
    }

    fn look_tab(&mut self, ui: &mut Ui) {
        section(ui, "Цвета", "", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14., 10.);
                for (look, name) in [
                    (Look::Graphite, "Графит"),
                    (Look::Black, "Чёрная"),
                    (Look::Midnight, "Полночь"),
                    (Look::Light, "Светлая"),
                ] {
                    sample(ui, &mut self.settings.look, look, name);
                }
            });
        });
        section(ui, "Размер", "Меняется и сочетаниями Ctrl+«плюс» и Ctrl+«минус».", |ui| {
            let before = self.settings.zoom;
            pills(ui, &mut self.settings.zoom, &[
                (90, "Мельче"),
                (100, "Обычный"),
                (115, "Крупнее"),
                (135, "Крупный"),
            ]);
            if before != self.settings.zoom {
                ui.ctx().set_zoom_factor(self.settings.zoom as f32 / 100.);
            }
        });
        section(ui, "В переписке", "", |ui| {
            let s = &mut self.settings;
            theme::switch(ui, &mut s.show_thinking, "Раскрывать рассуждения", "Видно, о чём модель думает, когда включено «Думать». Свернуть можно в любой момент");
            theme::switch(ui, &mut s.stats, "Время и скорость под ответом", "");
        });
    }

    fn model_tab(&mut self, ui: &mut Ui) {
        section(ui, "Беречь компьютер", "", |ui| {
            theme::switch(
                ui,
                &mut self.settings.gentle,
                "Тихий режим",
                "Модель занимает половину ядер процессора и уступает другим программам. Компьютер меньше греется, ответы медленнее. Работу видеокарты это не меняет",
            );
        });
        section(ui, "Сколько думать", "Когда под полем ввода включено «Думать».", |ui| {
            pills(ui, &mut self.settings.depth, &[
                (Level::Low, "Быстро"),
                (Level::Usual, "Обычно"),
                (Level::High, "Долго"),
            ]);
        });
        section(ui, "Фантазия", "«Точно» отвечает предсказуемее, «Смело» чаще удивляет: подходит для историй и идей.", |ui| {
            pills(ui, &mut self.settings.fantasy, &[
                (Level::Low, "Точно"),
                (Level::Usual, "Обычно"),
                (Level::High, "Смело"),
            ]);
        });
        section(ui, "Длина памяти разговора", "Чем больше, тем длиннее чат помнит модель, но тем больше нужно видеопамяти. Обычно лучше «Авто».", |ui| {
            pills(ui, &mut self.settings.context, &[
                (0, "Авто"),
                (8192, "8 тысяч"),
                (16384, "16 тысяч"),
                (32768, "32 тысячи"),
                (65536, "64 тысячи"),
            ]);
        });
        section(ui, "Когда держать модель в памяти", "", |ui| {
            theme::switch(ui, &mut self.settings.preload, "Включать вместе с приложением", "Первый ответ придёт быстрее. Иначе модель включится, когда вы начнёте писать");
            ui.add_space(4.);
            ui.label("Выключать без дела");
            pills(ui, &mut self.settings.auto_stop_minutes, &[
                (5, "Через 5 минут"),
                (15, "Через 15 минут"),
                (60, "Через час"),
                (0, "Никогда"),
            ]);
        });
        if !self.settings.model_path.is_empty() {
            section(ui, "Выбранная модель", "", |ui| {
                let size = self.model_size().map_or(String::new(), |g| format!(" · {g:.1} ГБ"));
                ui.label(theme::weak(format!("{}{size}", self.settings.model_path)));
                ui.horizontal(|ui| {
                    if ui.button("Другая модель").clicked() {
                        self.page = super::Page::Models;
                    }
                    if paths::log().is_file() && ui.button("Журнал модели").clicked() {
                        self.report(|_| platform::open_path(&paths::log()));
                    }
                    if !self.settings.llama_server_path.is_empty()
                        && ui.button("Вернуть встроенный движок").clicked()
                    {
                        self.settings.llama_server_path.clear();
                    }
                });
            });
        }
    }

    fn skills_tab(&mut self, ui: &mut Ui) {
        section(ui, "Помощники", "Большую задачу модель делит на части и поручает маленьким помощникам: они ищут и читают, а ей отдают выводы. Работают по очереди на той же модели, поэтому памяти больше не нужно.", |ui| {
            pills(ui, &mut self.settings.helpers, &[
                (0, "Без помощников"),
                (2, "До двух"),
                (3, "До трёх"),
                (5, "До пяти"),
            ]);
        });
        section(ui, "Что ещё умеет", "", |ui| {
            let s = &mut self.settings;
            theme::switch(ui, &mut s.windows, "Управлять окнами программ", "Нажимать кнопки и печатать в других программах. Без этого модель читает меньше инструкций и начинает отвечать быстрее");
            theme::switch(ui, &mut s.web, "Искать в интернете", "Запрос уходит поисковому сервису, остальной разговор остаётся здесь");
        });
        section(ui, "Рабочая папка", "Здесь помощник ищет и создаёт файлы, если вы не назвали другое место.", |ui| {
            let shown = if self.settings.workspace.is_empty() {
                format!("{} (рабочий стол)", crate::agent::policy::desktop().display())
            } else {
                self.settings.workspace.clone()
            };
            ui.label(theme::weak(shown));
            ui.horizontal(|ui| {
                if ui.button("Изменить").clicked() {
                    self.pick(ui.ctx(), Kind::PickFolder);
                }
                if !self.settings.workspace.is_empty() && ui.button("Рабочий стол").clicked() {
                    self.settings.workspace.clear();
                }
            });
        });
    }

    fn program_tab(&mut self, ui: &mut Ui) {
        section(ui, "Обновление", "", |ui| self.update_card(ui));
        section(ui, "Всегда под рукой", "", |ui| {
            theme::switch(ui, &mut self.settings.summon, "Вызывать по Ctrl+Alt+Пробел", "Окно появится поверх любой программы, второе нажатие уберёт его");
            theme::switch(ui, &mut self.settings.flash, "Мигать, когда ответ готов", "Значок на панели задач мигнёт, если вы ушли в другую программу");
            let mut on = self.autostart;
            if theme::switch(ui, &mut on, "Запускать вместе с Windows", "Откроется свёрнутым, модель включится, когда понадобится") {
                self.report(|_| presence::set_autostart(on));
                self.autostart = presence::autostart();
            }
        });
        section(ui, "Файлы", "Чаты, модели и движок лежат в одной папке. Чтобы удалить приложение, удалите её.", |ui| {
            ui.label(theme::weak(paths::root().display().to_string()));
            if ui.button(format!("{}  Открыть папку", icon::FOLDER_OPEN)).clicked() {
                self.report(|_| platform::open_path(paths::root()));
            }
        });
        section(ui, "Клавиши", "", |ui| {
            for (keys, what) in [
                ("Ctrl+N", "новый чат"),
                ("Ctrl+,", "настройки"),
                ("Esc", "остановить ответ или вернуться в чат"),
                ("Shift+Enter", "новая строка"),
                ("Ctrl+Alt+F8", "остановить управление окнами из любой программы"),
            ] {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(110., 20.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(110.);
                        ui.label(RichText::new(keys).size(13.5));
                    });
                    ui.label(theme::weak(what));
                });
            }
        });
    }

    fn update_card(&mut self, ui: &mut Ui) {
        let version = format!("Сейчас версия {}", env!("CARGO_PKG_VERSION"));
        let loading = self.job.as_ref().filter(|j| j.kind == Kind::Update);
        let loading = loading.map(|j| (j.label.clone(), j.part.unwrap_or(0.), j.stop.clone()));
        Frame::new()
            .fill(theme::c().raised)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some((label, part, stop)) = loading {
                    ui.label("Скачиваю новую версию");
                    ui.add(egui::ProgressBar::new(part).desired_height(6.).fill(theme::c().good));
                    ui.horizontal(|ui| {
                        ui.label(theme::weak(if label.is_empty() { "Подключаюсь".to_owned() } else { label }));
                        if theme::quiet(ui, "Отменить", "").clicked() {
                            stop.store(true, std::sync::atomic::Ordering::Release);
                        }
                    });
                    return;
                }
                if self.fresh.is_some() {
                    ui.label("Новая версия скачана");
                    ui.label(theme::weak("Приложение закроется и сразу откроется снова."));
                    if theme::primary(ui, "Перезапустить и обновить").clicked() {
                        self.relaunch(ui.ctx());
                    }
                    return;
                }
                let state = self.update.state();
                match &state {
                    update::State::Found(release) => {
                        ui.label(format!("На GitHub есть новая версия: {}", release.version));
                        ui.label(theme::weak(format!(
                            "{version}. Скачается {} МБ, приложение перезапустится само. Чаты и модели останутся.",
                            release.bytes.div_ceil(1_000_000)
                        )));
                    }
                    update::State::Latest => {
                        ui.label("У вас самая новая версия");
                        ui.label(theme::weak(&version));
                    }
                    update::State::Checking => {
                        ui.horizontal(|ui| {
                            ui.label("Проверяю обновления");
                            theme::busy(ui);
                        });
                        ui.label(theme::weak(&version));
                    }
                    update::State::Failed(why) => {
                        ui.label(why);
                        ui.label(theme::weak(&version));
                    }
                    update::State::Unknown => {
                        ui.label(&version);
                    }
                }
                ui.horizontal(|ui| {
                    if matches!(state, update::State::Found(_)) {
                        if theme::primary(ui, "Обновить").clicked() {
                            self.renew(ui.ctx());
                        }
                    } else if state != update::State::Checking
                        && theme::second(ui, "Проверить обновления").clicked()
                    {
                        self.update.run(ui.ctx());
                    }
                    if theme::quiet(ui, "Страница на GitHub", "").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(update::PAGE));
                    }
                });
            });
    }
}
