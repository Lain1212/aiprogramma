use super::{App, Pick, Tab, theme};
use crate::{
    hub::{Hub, Kind},
    paths, platform, presence,
    storage::{Level, Look, Tone},
    update,
};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Sense, Stroke, Ui, vec2};
use egui_phosphor::regular as icon;

pub(super) fn section(ui: &mut Ui, title: &str, about: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(18.);
    ui.label(theme::title(title, 16.));
    if !about.is_empty() {
        ui.label(theme::weak(about));
    }
    ui.add_space(2.);
    body(ui);
}

fn note(ui: &mut Ui, name: &str, text: &mut String, stored: &str, hint: &str) -> bool {
    theme::notes(ui, name, 120., text, hint);
    let mut save = false;
    if stored != *text {
        ui.horizontal(|ui| {
            save = theme::primary(ui, "Сохранить").clicked();
            if theme::second(ui, "Отменить").clicked() {
                *text = stored.to_owned();
            }
        });
    }
    save
}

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
        bar(40., 54., 64., colors.field);
        paint.circle_filled(rect.min + vec2(98., 57.5), 4., colors.accent);
        let over = theme::heat(ui, response.id).min(1.);
        let calm = theme::blend(theme::c().line, theme::c().weak, over);
        let edge = if chosen { theme::c().accent } else { calm };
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
    pub(super) fn settings_page(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::c().back)).show(ctx, |ui| {
            ui.add_space(34.);
            theme::column(ui, |ui| self.settings_tabs(ui));
            ui.add_space(6.);
            self.appear(hub, ui);
            ScrollArea::vertical().id_salt(self.tab as usize).auto_shrink(false).show(ui, |ui| {
                theme::column(ui, |ui| self.settings_body(hub, ui));
                ui.add_space(40.);
            });
        });
    }

    fn settings_tabs(&mut self, ui: &mut Ui) {
        ui.label(theme::headline("Настройки", 28.));
        ui.add_space(6.);
        let tabs = [
            (Tab::Talk, icon::CHAT_TEXT, "Общение"),
            (Tab::Look, icon::PALETTE, "Вид"),
            (Tab::Model, icon::CPU, "Модель"),
            (Tab::Skills, icon::ROBOT, "Возможности"),
            (Tab::Voice, icon::MICROPHONE, "Голос"),
            (Tab::Phone, icon::DEVICE_MOBILE, "Телефон"),
            (Tab::Links, icon::PLUGS_CONNECTED, "Подключения"),
            (Tab::Plans, icon::CLOCK, "Расписание"),
            (Tab::Program, icon::GEAR, "Приложение"),
        ]
        .map(|(tab, mark, name)| (tab, format!("{mark}  {name}")));
        let tabs = tabs.each_ref().map(|(tab, name)| (*tab, name.as_str()));
        theme::tabs(ui, &mut self.tab, &tabs);
    }

    fn settings_body(&mut self, hub: &mut Hub, ui: &mut Ui) {
        if let Some(text) = &hub.notice {
            ui.add_space(8.);
            ui.label(RichText::new(text).color(theme::c().bad));
        }
        match self.tab {
            Tab::Talk => self.talk_tab(hub, ui),
            Tab::Look => self.look_tab(hub, ui),
            Tab::Model => self.model_tab(hub, ui),
            Tab::Skills => self.skills_tab(hub, ui),
            Tab::Voice => self.voice_tab(hub, ui),
            Tab::Phone => self.phone_tab(hub, ui),
            Tab::Links => self.links_tab(hub, ui),
            Tab::Plans => self.plans_tab(hub, ui),
            Tab::Program => self.program_tab(hub, ui),
        }
    }

    fn talk_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Как отвечать", "", |ui| {
            theme::pills(ui, &mut hub.desk.settings.tone, &[
                (Tone::Usual, "Обычно"),
                (Tone::Short, "Коротко"),
                (Tone::Detailed, "Подробно"),
                (Tone::Friendly, "По-дружески"),
            ]);
        });
        section(ui, "Пожелания", "Помощник учтёт их в каждом ответе.", |ui| {
            let hint = "Например: называй меня по имени, пиши код с комментариями на русском";
            if note(ui, "wishes", &mut self.wishes, &hub.desk.settings.wishes, hint) {
                hub.desk.settings.wishes = self.wishes.clone();
            }
        });
        section(ui, "Память", "Что помощник помнит о вас во всех чатах. Он дополняет её сам, когда вы просите запомнить.", |ui| {
            let stored = hub.desk.store.read_memory();
            if note(ui, "memory", &mut self.memory, &stored, "Пока пусто") {
                hub.report(|hub| hub.desk.store.save_memory(&self.memory));
                hub.desk.agent.forget_instructions();
            }
            ui.add_space(8.);
            theme::switch(ui, &mut hub.desk.settings.recall, "Помнить прошлые чаты", "Когда вы ссылаетесь на старый разговор, помощник найдёт его сам. Поиск идёт на этом компьютере");
        });
    }

    fn look_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Цвета", "", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14., 10.);
                for (look, name) in [
                    (Look::Graphite, "Как Claude"),
                    (Look::Black, "Как Codex"),
                    (Look::Midnight, "Полночь"),
                    (Look::Light, "Светлая"),
                ] {
                    sample(ui, &mut hub.desk.settings.look, look, name);
                }
            });
        });
        section(ui, "Размер", "Меняется и сочетаниями Ctrl+«плюс» и Ctrl+«минус».", |ui| {
            let before = hub.desk.settings.zoom;
            theme::pills(ui, &mut hub.desk.settings.zoom, &[
                (90, "Мельче"),
                (100, "Обычный"),
                (115, "Крупнее"),
                (135, "Крупный"),
            ]);
            if before != hub.desk.settings.zoom {
                ui.ctx().set_zoom_factor(hub.desk.settings.zoom as f32 / 100.);
            }
        });
        section(ui, "В переписке", "", |ui| {
            let s = &mut hub.desk.settings;
            theme::switch(ui, &mut s.show_thinking, "Раскрывать рассуждения", "Видно, о чём модель думает, когда включено «Думать». Свернуть можно в любой момент");
            theme::switch(ui, &mut s.stats, "Время и скорость под ответом", "");
        });
    }

    fn model_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Беречь компьютер", "", |ui| {
            theme::switch(
                ui,
                &mut hub.desk.settings.gentle,
                "Тихий режим",
                "Модель занимает половину ядер процессора и уступает другим программам. Компьютер меньше греется, ответы медленнее. Работу видеокарты это не меняет",
            );
        });
        section(ui, "Сколько думать", "Когда под полем ввода включено «Думать». На медленном компьютере раздумья сами становятся короче, «Долго» снимает это ограничение.", |ui| {
            theme::pills(ui, &mut hub.desk.settings.depth, &[
                (Level::Low, "Быстро"),
                (Level::Usual, "Обычно"),
                (Level::High, "Долго"),
            ]);
        });
        section(ui, "Фантазия", "«Точно» отвечает предсказуемее, «Смело» чаще удивляет: подходит для историй и идей.", |ui| {
            theme::pills(ui, &mut hub.desk.settings.fantasy, &[
                (Level::Low, "Точно"),
                (Level::Usual, "Обычно"),
                (Level::High, "Смело"),
            ]);
        });
        section(ui, "Длина памяти разговора", "Чем больше, тем длиннее чат помнит модель, но тем больше нужно видеопамяти. Обычно лучше «Авто».", |ui| {
            theme::pills(ui, &mut hub.desk.settings.context, &[
                (0, "Авто"),
                (8192, "8 тысяч"),
                (16384, "16 тысяч"),
                (32768, "32 тысячи"),
                (65536, "64 тысячи"),
            ]);
        });
        section(ui, "Когда держать модель в памяти", "", |ui| {
            theme::switch(ui, &mut hub.desk.settings.preload, "Включать вместе с приложением", "Первый ответ придёт быстрее. Иначе модель включится, когда вы начнёте писать");
            ui.add_space(4.);
            ui.label("Выключать без дела");
            theme::pills(ui, &mut hub.desk.settings.auto_stop_minutes, &[
                (5, "Через 5 минут"),
                (15, "Через 15 минут"),
                (60, "Через час"),
                (0, "Никогда"),
            ]);
        });
        if !hub.desk.settings.model_path.is_empty() {
            section(ui, "Выбранная модель", "", |ui| {
                let size = self.model_size(hub).map_or(String::new(), |g| format!(" · {g:.1} ГБ"));
                ui.label(theme::weak(format!("{}{size}", hub.desk.settings.model_path)));
                ui.horizontal(|ui| {
                    if theme::second(ui, "Другая модель").clicked() {
                        self.page = super::Page::Models;
                    }
                    if paths::log().is_file() && theme::second(ui, "Журнал модели").clicked() {
                        hub.report(|_| platform::open_path(&paths::log()));
                    }
                    if !hub.desk.settings.llama_server_path.is_empty()
                        && theme::second(ui, "Вернуть встроенный движок").clicked()
                    {
                        hub.desk.settings.llama_server_path.clear();
                    }
                });
            });
        }
    }

    fn skills_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Помощники", "Большую задачу модель делит на части и поручает маленьким помощникам: они ищут и читают, а ей отдают выводы. Работают по очереди. Если скачана ещё и модель полегче и с ней выйдет раньше, читать будет она.", |ui| {
            theme::pills(ui, &mut hub.desk.settings.helpers, &[
                (0, "Без помощников"),
                (2, "До двух"),
                (3, "До трёх"),
                (5, "До пяти"),
            ]);
        });
        section(ui, "Что ещё умеет", "", |ui| {
            let s = &mut hub.desk.settings;
            theme::switch(ui, &mut s.browser, "Работать на сайтах", "Открывать своё окно браузера, нажимать, заполнять формы. Войти на сайты нужно один раз в этом окне");
            theme::switch(ui, &mut s.windows, "Управлять окнами программ", "Нажимать кнопки и печатать в других программах. Без этого модель читает меньше инструкций и начинает отвечать быстрее");
            theme::switch(ui, &mut s.pointer, "Показывать указатель помощника", "Видно, куда он идёт и что нажимает. Ваша мышь остаётся свободной");
            theme::switch(ui, &mut s.web, "Искать в интернете", "Запрос уходит поисковому сервису, остальной разговор остаётся здесь");
        });
        section(ui, "Куда сохранять", "Любой диск и любая папка. В чате можно назвать и другое место.", |ui| {
            for (name, about, pick) in [
                ("Файлы", "Здесь помощник создаёт и ищет файлы", Pick::Folder),
                ("Картинки", "Снимки экрана, картинки из чатов и те, что сделает модель. Картинки из чата удаляются вместе с ним", Pick::Pictures),
            ] {
                ui.label(name);
                ui.label(theme::weak(about));
                self.place(hub, ui, pick, false);
                ui.add_space(8.);
            }
        });
    }

    fn program_tab(&mut self, hub: &mut Hub, ui: &mut Ui) {
        section(ui, "Обновление", "", |ui| self.update_card(hub, ui));
        section(ui, "Всегда под рукой", "", |ui| {
            theme::switch(ui, &mut hub.desk.settings.stay, "Работать, когда окно закрыто", "Помощник доделает задачу и ответит телефону, а программа останется значком у часов. Выйти совсем можно через этот значок");
            theme::switch(ui, &mut hub.desk.settings.line, "Строка поверх любой программы: Ctrl+Alt+Пробел", "Выделите текст где угодно, нажмите и напишите «переведи» или «ответь на это». Без выделенного можно просто спросить");
            theme::switch(ui, &mut hub.desk.settings.flash, "Сообщать, что ответ готов", "Если вы ушли в другую программу, мигнёт значок на панели задач, а без окна появится подсказка у часов");
            self.autostart_switch(hub, ui);
        });
        section(ui, "Файлы", "Чаты, модели и движок лежат в одной папке. Чтобы удалить приложение, удалите её.", |ui| {
            ui.label(theme::weak(paths::root().display().to_string()));
            if theme::second(ui, format!("{}  Открыть папку", icon::FOLDER_OPEN)).clicked() {
                hub.report(|_| platform::open_path(paths::root()));
            }
        });
        section(ui, "Клавиши", "", |ui| {
            for (keys, what) in [
                ("Ctrl+N", "новый чат"),
                ("Ctrl+K", "поиск по чатам"),
                ("Ctrl+B", "показать или скрыть список чатов"),
                ("Ctrl+,", "настройки"),
                ("/", "вызвать навык из плагина"),
                ("Esc", "остановить ответ или вернуться в чат"),
                ("Shift+Enter", "новая строка"),
                ("Ctrl+Alt+Пробел", "строка поверх любой программы"),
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

    pub(super) fn autostart_switch(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let mut on = self.autostart;
        if theme::switch(ui, &mut on, "Запускать вместе с Windows", "Появится только значок у часов, модель включится, когда понадобится") {
            hub.report(|_| presence::set_autostart(on));
            self.autostart = presence::autostart();
        }
    }

    fn update_card(&mut self, hub: &mut Hub, ui: &mut Ui) {
        let version = format!("Сейчас версия {}", env!("CARGO_PKG_VERSION"));
        Frame::new()
            .fill(theme::c().raised)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(job) = hub.jobs.get(Kind::Update) {
                    ui.label("Скачиваю новую версию");
                    theme::progress(ui, "update", job.part(), f32::INFINITY);
                    ui.horizontal(|ui| {
                        ui.label(theme::weak(job.label()));
                        if theme::quiet(ui, "Отменить", "").clicked() {
                            job.stop();
                        }
                    });
                    return;
                }
                if hub.fresh.is_some() {
                    ui.label("Новая версия скачана");
                    ui.label(theme::weak("Приложение закроется и сразу откроется снова."));
                    if theme::primary(ui, "Перезапустить и обновить").clicked() {
                        hub.relaunch();
                    }
                    return;
                }
                let state = hub.update.state();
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
                            hub.renew();
                        }
                    } else if state != update::State::Checking
                        && theme::second(ui, "Проверить обновления").clicked()
                    {
                        hub.look_for_update();
                    }
                    if theme::quiet(ui, "Страница на GitHub", "").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(update::PAGE));
                    }
                });
            });
    }
}
