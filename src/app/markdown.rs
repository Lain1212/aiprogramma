//! Ответы модели: заголовки, списки, код, таблицы, ссылки.
use super::theme;
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Label, Layout, Margin, RichText, ScrollArea,
    Sense, Stroke, TextFormat, Ui, text::LayoutJob, text_selection::LabelSelectionState, vec2,
};
use egui_phosphor::regular as icon;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Debug, Default)]
struct Line {
    job: LayoutJob,
    /// Места ссылок в символах.
    links: Vec<(Range<usize>, String)>,
}

#[derive(Debug)]
enum Block {
    Text(Line),
    Code(String, String),
    List(Option<u64>, Vec<Vec<Block>>),
    Quote(Vec<Block>),
    Table(Vec<Vec<Line>>),
    Rule,
}

#[derive(Default)]
struct Reader {
    line: Line,
    bold: usize,
    italic: usize,
    strike: usize,
    heading: f32,
    /// Второстепенный текст: мельче и бледнее.
    quiet: bool,
    link: Option<(usize, String)>,
}

impl Reader {
    fn format(&self, code: bool) -> TextFormat {
        let size = match (self.quiet, self.heading > 0.) {
            (false, true) => self.heading,
            (false, false) => 15.,
            (true, _) => 14.,
        };
        let color = if self.quiet { theme::c().weak } else { theme::c().text };
        let strong = self.bold > 0 || self.heading > 0.;
        let font = if code {
            FontId::monospace(size - 1.5)
        } else if strong {
            FontId::new(size, theme::bold())
        } else {
            FontId::proportional(size)
        };
        TextFormat {
            font_id: font,
            // Подложка кода по высоте букв, а не всей строки.
            line_height: (!code).then(|| (size * 1.45).round()),
            color: if self.link.is_some() { theme::c().link } else { color },
            background: if code { theme::c().raised } else { Color32::TRANSPARENT },
            italics: self.italic > 0,
            strikethrough: if self.strike > 0 {
                Stroke::new(1_f32, color)
            } else {
                Stroke::NONE
            },
            valign: Align::Center,
            ..Default::default()
        }
    }

    fn push(&mut self, text: &str, code: bool) {
        let format = self.format(code);
        self.line.job.append(text, 0., format);
    }

    fn flush(&mut self, out: &mut Vec<Block>) {
        let line = std::mem::take(&mut self.line);
        if !line.job.text.trim().is_empty() {
            out.push(Block::Text(line));
        }
    }

    /// Читает до закрывающего тега своего уровня.
    fn blocks<'a>(&mut self, events: &mut impl Iterator<Item = Event<'a>>) -> Vec<Block> {
        let mut out = Vec::new();
        while let Some(event) = events.next() {
            match event {
                Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => self.push(&t, false),
                Event::Code(t) => self.push(&t, true),
                Event::SoftBreak | Event::HardBreak => self.push("\n", false),
                Event::TaskListMarker(done) => {
                    self.push(if done { icon::CHECK_SQUARE } else { icon::SQUARE }, false);
                    self.push("  ", false);
                }
                Event::Rule => {
                    self.flush(&mut out);
                    out.push(Block::Rule);
                }
                Event::Start(tag) => self.start(tag, events, &mut out),
                Event::End(end) => match end {
                    TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
                    TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
                    TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
                    TagEnd::Link | TagEnd::Image => {
                        if let Some((start, url)) = self.link.take() {
                            let end = self.line.job.text.chars().count();
                            self.line.links.push((start..end, url));
                        }
                    }
                    TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(&mut out),
                    TagEnd::Heading(_) => {
                        self.flush(&mut out);
                        self.heading = 0.;
                    }
                    // Конец списка, пункта, цитаты или ячейки, которую читаем.
                    _ => break,
                },
                _ => (),
            }
        }
        self.flush(&mut out);
        out
    }

    fn start<'a>(
        &mut self,
        tag: Tag<'a>,
        events: &mut impl Iterator<Item = Event<'a>>,
        out: &mut Vec<Block>,
    ) {
        match tag {
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                let start = self.line.job.text.chars().count();
                self.link = Some((start, dest_url.into_string()));
            }
            Tag::Heading { level, .. } => {
                self.flush(out);
                self.heading = [22., 19., 17., 16.][(level as usize - 1).min(3)];
            }
            Tag::CodeBlock(kind) => {
                self.flush(out);
                let language = match kind {
                    CodeBlockKind::Fenced(name) => name.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                let mut code = String::new();
                for event in events.by_ref() {
                    match event {
                        Event::Text(t) => code.push_str(&t),
                        Event::End(_) => break,
                        _ => (),
                    }
                }
                out.push(Block::Code(language, code.trim_end().to_owned()));
            }
            Tag::List(first) => {
                self.flush(out);
                let mut items = Vec::new();
                while let Some(Event::Start(Tag::Item)) = events.next() {
                    items.push(self.blocks(events));
                }
                out.push(Block::List(first, items));
            }
            Tag::BlockQuote(_) => {
                self.flush(out);
                out.push(Block::Quote(self.blocks(events)));
            }
            Tag::Table(_) => {
                self.flush(out);
                out.push(Block::Table(self.table(events)));
            }
            _ => (),
        }
    }

    fn table<'a>(&mut self, events: &mut impl Iterator<Item = Event<'a>>) -> Vec<Vec<Line>> {
        let mut rows: Vec<Vec<Line>> = Vec::new();
        while let Some(event) = events.next() {
            match event {
                Event::Start(Tag::TableHead) => {
                    self.bold += 1;
                    rows.push(Vec::new());
                }
                Event::End(TagEnd::TableHead) => self.bold = self.bold.saturating_sub(1),
                Event::Start(Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => {
                    let cell = self.blocks(events).into_iter().find_map(|b| match b {
                        Block::Text(line) => Some(line),
                        _ => None,
                    });
                    if let Some(row) = rows.last_mut() {
                        row.push(cell.unwrap_or_default());
                    }
                }
                Event::End(TagEnd::Table) => break,
                _ => (),
            }
        }
        rows
    }
}

fn parse(text: &str, quiet: bool) -> Vec<Block> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    Reader { quiet, ..Reader::default() }.blocks(&mut Parser::new_ext(text, options))
}

pub(super) fn show(ui: &mut Ui, text: &str) {
    render(ui, text, false);
}

/// То же для рассуждений и найденного в интернете.
pub(super) fn show_quiet(ui: &mut Ui, text: &str) {
    render(ui, text, true);
}

fn render(ui: &mut Ui, text: &str, quiet: bool) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = if quiet { 7. } else { 9. };
        blocks(ui, parse(text, quiet), quiet);
    });
}

fn blocks(ui: &mut Ui, blocks: Vec<Block>, quiet: bool) {
    for (index, block) in blocks.into_iter().enumerate() {
        ui.push_id(index, |ui| match block {
            Block::Text(line) => self::line(ui, line),
            Block::Code(language, code) => self::code(ui, &language, &code),
            Block::Rule => {
                ui.separator();
            }
            Block::Quote(inner) => {
                let response = ui.horizontal(|ui| {
                    ui.add_space(8.);
                    ui.vertical(|ui| self::blocks(ui, inner, quiet));
                });
                let rect = response.response.rect;
                let bar = egui::Rect::from_min_size(rect.min, vec2(3., rect.height()));
                ui.painter().rect_filled(bar, CornerRadius::same(2), theme::c().line);
            }
            Block::List(first, items) => list(ui, first, items, quiet),
            Block::Table(rows) => table(ui, rows),
        });
    }
}

fn list(ui: &mut Ui, first: Option<u64>, items: Vec<Vec<Block>>, quiet: bool) {
    ui.spacing_mut().item_spacing.y = 5.;
    let width = if first.is_some() { 26. } else { 18. };
    for (index, item) in items.into_iter().enumerate() {
        ui.push_id(index, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let (rect, _) = ui.allocate_exact_size(vec2(width, 22.), Sense::hover());
                match first {
                    Some(n) => {
                        // Тот же формат, что у текста пункта: иначе строки не совпадут.
                        let format = TextFormat { color: theme::c().weak, ..Reader { quiet, ..Reader::default() }.format(false) };
                        let number = format!("{}.", n + index as u64);
                        let number = ui.fonts_mut(|f| f.layout_job(LayoutJob::single_section(number, format)));
                        let at = egui::pos2(rect.right() - number.size().x, rect.top());
                        ui.painter().galley(at, number, theme::c().weak);
                    }
                    None => {
                        let at = egui::pos2(rect.right() - 5., rect.center().y - 1.);
                        ui.painter().circle_filled(at, 2.5, theme::c().weak);
                    }
                }
                ui.vertical(|ui| blocks(ui, item, quiet));
            });
        });
    }
}

fn line(ui: &mut Ui, line: Line) {
    let label = Label::new(line.job).wrap().sense(Sense::click_and_drag());
    let (at, galley, response) = label.layout_in_ui(ui);
    if !ui.is_rect_visible(response.rect) {
        return;
    }
    let over = response.hover_pos().and_then(|pointer| {
        let index = galley.cursor_from_pos(pointer - at).index;
        line.links.iter().find(|(range, _)| range.contains(&index)).map(|(_, url)| url)
    });
    if let Some(url) = over {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        // Адрес пишет модель. Открываем только страницы, но не файлы и программы.
        if response.clicked() && (url.starts_with("https://") || url.starts_with("http://")) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
    LabelSelectionState::label_text_selection(
        ui,
        &response,
        at,
        galley,
        theme::c().text,
        Stroke::NONE,
    );
    if let Some(url) = over {
        response.on_hover_text(url);
    }
}

fn code(ui: &mut Ui, language: &str, code: &str) {
    Frame::new()
        .fill(theme::c().side)
        .stroke(Stroke::new(1_f32, theme::c().line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin { left: 14, right: 8, top: 6, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.;
            ui.horizontal(|ui| {
                ui.label(theme::weak(language).size(12.));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::quiet(ui, icon::COPY, "Скопировать код").clicked() {
                        ui.ctx().copy_text(code.to_owned());
                    }
                });
            });
            ScrollArea::horizontal().show(ui, |ui| {
                ui.add(Label::new(RichText::new(code).monospace()).extend());
            });
        });
}

fn table(ui: &mut Ui, rows: Vec<Vec<Line>>) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let width = (ui.available_width() / columns as f32 - 24.).max(80.);
    Frame::new()
        .stroke(Stroke::new(1_f32, theme::c().line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ScrollArea::horizontal().show(ui, |ui| {
                egui::Grid::new("table").spacing(vec2(24., 8.)).max_col_width(width).show(ui, |ui| {
                    for row in rows {
                        for (index, cell) in row.into_iter().enumerate() {
                            ui.push_id(index, |ui| line(ui, cell));
                        }
                        ui.end_row();
                    }
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(blocks: &[Block]) -> String {
        blocks
            .iter()
            .map(|b| match b {
                Block::Text(l) => l.job.text.clone(),
                Block::Code(name, code) => format!("<{name}:{code}>"),
                Block::Rule => "---".into(),
                Block::Quote(inner) => format!("q({})", outline(inner)),
                Block::List(first, items) => {
                    let items: Vec<_> = items.iter().map(|i| outline(i)).collect();
                    format!("{first:?}[{}]", items.join("; "))
                }
                Block::Table(rows) => rows
                    .iter()
                    .map(|r| r.iter().map(|c| c.job.text.as_str()).collect::<Vec<_>>().join(","))
                    .collect::<Vec<_>>()
                    .join("/"),
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn structure_survives_nesting() {
        let text = "# Заголовок\nтекст **важно**\n\n1. раз\n   - внутри\n2. два\n\n> цитата\n\n---\n\n```rs\nlet a;\n```\n\n|A|B|\n|-|-|\n|1|2|\n\nконец";
        assert_eq!(
            outline(&parse(text, false)),
            "Заголовок | текст важно | Some(1)[раз | None[внутри]; два] | q(цитата) | --- | <rs:let a;> | A,B/1,2 | конец"
        );
        // Незакрытый код во время печати ответа.
        assert_eq!(outline(&parse("```py\nprint(1", true)), "<py:print(1>");
        assert_eq!(outline(&parse("", false)), "");
    }

    #[test]
    fn links_know_their_place() {
        let blocks = parse("Смотри [сюда](https://a.b) и **[туда](file:///c)**", false);
        let Block::Text(line) = &blocks[0] else { panic!() };
        assert_eq!(line.links[0], (7..11, "https://a.b".to_owned()));
        assert_eq!(line.links[1].0, 14..18);
    }
}
