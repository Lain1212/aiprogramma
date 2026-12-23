use super::{App, Pick, theme};
use crate::{hub::Hub, platform};
use anyhow::{Context, Result};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Layout, Modifiers,
    Rect, Response, Sense, Shape, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2,
    emath::easing, epaint::RectShape, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

/// Просмотр картинки поверх чата.
pub(super) struct Viewer {
    pictures: Vec<PathBuf>,
    at: usize,
    shown: Option<(usize, TextureHandle)>,
    zoom: f32,
    shift: Vec2,
    since: f64,
}

enum Act {
    Copy,
    Save,
    Folder,
}

impl App {
    pub(super) fn view_picture(&mut self, hub: &Hub, ctx: &egui::Context, name: &str) {
        let sent = hub.desk.current.messages.iter().flat_map(|message| &message.images);
        let names: Vec<&String> = sent.chain(&hub.draft.images).collect();
        let Some(at) = names.iter().position(|known| *known == name) else { return };
        let path = |name: &&String| hub.desk.store.image_path(name).unwrap_or_default();
        let pictures = names.iter().map(path).collect();
        let since = ctx.input(|i| i.time);
        ctx.memory_mut(|memory| memory.stop_text_input());
        self.viewer = Some(Viewer { pictures, at, shown: None, zoom: 1., shift: Vec2::ZERO, since });
    }

    pub(super) fn viewer(&mut self, hub: &mut Hub, ctx: &egui::Context) {
        let Some(mut view) = self.viewer.take() else { return };
        if let Err(e) = view.load(ctx) {
            hub.notice = Some(format!("{e:#}"));
            return;
        }
        let since = ctx.input(|i| i.time) - view.since;
        let part = easing::cubic_out((since as f32 / 0.15).clamp(0., 1.));
        if part < 1. {
            ctx.request_repaint();
        }
        let (mut act, mut close) = (None, false);
        let modal = egui::Modal::new("viewer".into())
            .frame(Frame::NONE)
            .backdrop_color(Color32::from_black_alpha((220. * part) as u8))
            .show(ctx, |ui| {
                ui.multiply_opacity(part);
                let size = ui.ctx().content_rect().size();
                let (room, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
                close |= view.picture(ui, room, &response, 0.96 + 0.04 * part);
                view.turn(ui, room);
                close |= bar(ui, room, &mut act);
            });
        let path = view.pictures[view.at].clone();
        if !close && !modal.should_close() {
            self.viewer = Some(view);
        }
        match act {
            Some(Act::Copy) => hub.report(|_| copy(&path)),
            Some(Act::Folder) => {
                hub.report(|_| platform::open_path(path.parent().context("Нет папки")?))
            }
            Some(Act::Save) => self.save_picture(path),
            None => (),
        }
    }

    fn save_picture(&mut self, from: PathBuf) {
        self.dialog(Pick::Picture, move || {
            let name = from.file_name().unwrap_or_default().to_string_lossy();
            let to = rfd::FileDialog::new()
                .set_title("Сохранить картинку")
                .set_file_name(name)
                .save_file();
            if let Some(to) = &to {
                std::fs::copy(&from, to).with_context(|| format!("Нет доступа к {}", to.display()))?;
            }
            Ok(to)
        });
    }
}

fn open(path: &Path) -> Result<image::RgbaImage> {
    let bytes = std::fs::read(path).context("Картинка не найдена")?;
    Ok(image::load_from_memory(&bytes).context("Картинка повреждена")?.to_rgba8())
}

fn copy(path: &Path) -> Result<()> {
    let picture = open(path)?;
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let bytes = picture.into_raw().into();
    arboard::Clipboard::new()?.set_image(arboard::ImageData { width, height, bytes })?;
    Ok(())
}

impl Viewer {
    fn load(&mut self, ctx: &egui::Context) -> Result<()> {
        if self.shown.as_ref().is_some_and(|(at, _)| *at == self.at) {
            return Ok(());
        }
        let picture = open(&self.pictures[self.at])?;
        let size = [picture.width() as usize, picture.height() as usize];
        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &picture);
        let smooth = TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..TextureOptions::LINEAR
        };
        self.shown = Some((self.at, ctx.load_texture("viewer", pixels, smooth)));
        (self.zoom, self.shift) = (1., Vec2::ZERO);
        Ok(())
    }

    /// Возвращает true, если нажали мимо картинки.
    fn picture(&mut self, hub: &Hub, ui: &Ui, room: Rect, response: &Response, scale: f32) -> bool {
        let Some((_, texture)) = &self.shown else { return true };
        let size = texture.size_vec2();
        let free = (room.size() - vec2(130., 120.)).max(vec2(80., 80.));
        let fit = (free / size).min_elem().min(1.);
        let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let most = (4. / fit).max(2.);
        let mut zoom = self.zoom * (wheel * 0.004).exp() * pinch;
        if response.double_clicked() {
            zoom = if self.zoom > 1.01 { 1. } else { (1. / fit).max(2.) };
        }
        let zoom = zoom.clamp(1., most);
        if let Some(pointer) = response.hover_pos() {
            let from = pointer - room.center() - self.shift;
            self.shift += from * (1. - zoom / self.zoom);
        }
        self.zoom = zoom;
        self.shift += response.drag_delta();
        let edge = ((size * fit * zoom - room.size()) / 2. + vec2(60., 60.)).max(Vec2::ZERO);
        self.shift = if zoom > 1.01 { self.shift.clamp(-edge, edge) } else { Vec2::ZERO };
        let place = Rect::from_center_size(room.center() + self.shift, size * fit * zoom * scale);
        egui::Image::new(texture).corner_radius(CornerRadius::same(6)).paint_at(ui, place);
        let inside = response.hover_pos().is_some_and(|pointer| place.contains(pointer));
        ui.ctx().set_cursor_icon(match inside {
            true if response.dragged() => CursorIcon::Grabbing,
            true if zoom > 1.01 => CursorIcon::Grab,
            true => CursorIcon::ZoomIn,
            false => CursorIcon::Default,
        });
        response.clicked() && !inside
    }

    fn turn(&mut self, ui: &Ui, room: Rect) {
        let last = self.pictures.len() - 1;
        if last == 0 {
            return;
        }
        let key = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let (left, right) = (room.left_center() + vec2(36., 0.), room.right_center() - vec2(36., 0.));
        if (self.at > 0 && arrow(ui, left, icon::CARET_LEFT)) | key(Key::ArrowLeft) {
            self.at = self.at.saturating_sub(1);
        }
        if (self.at < last && arrow(ui, right, icon::CARET_RIGHT)) | key(Key::ArrowRight) {
            self.at = (self.at + 1).min(last);
        }
        let text = format!("{} из {}", self.at + 1, last + 1);
        let text = ui.painter().layout_no_wrap(text, FontId::proportional(13.5), theme::c().text);
        let place = Rect::from_center_size(room.center_bottom() - vec2(0., 30.), text.size());
        ui.painter().rect_filled(place.expand2(vec2(12., 6.)), CornerRadius::same(12), theme::c().raised);
        ui.painter().galley(place.min, text, theme::c().text);
    }
}

fn arrow(ui: &Ui, at: egui::Pos2, mark: &str) -> bool {
    let area = Rect::from_center_size(at, vec2(40., 40.));
    let response = ui.interact(area, Id::new(("viewer", mark)), Sense::click());
    let heat = theme::heat(ui, response.id).min(1.);
    let fill = theme::blend(theme::c().raised, theme::c().hover, heat);
    ui.painter().circle_filled(at, 20., fill);
    ui.painter().text(at, Align2::CENTER_CENTER, mark, FontId::proportional(18.), theme::c().text);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn bar(ui: &mut Ui, room: Rect, act: &mut Option<Act>) -> bool {
    let place = Rect::from_min_size(room.right_top() + vec2(-216., 16.), vec2(196., 32.));
    let layout = Layout::right_to_left(Align::Center);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place).layout(layout));
    let under = ui.painter().add(Shape::Noop);
    ui.spacing_mut().item_spacing.x = 2.;
    let close = theme::quiet(&mut ui, icon::X, "Закрыть (Esc)").clicked();
    if theme::quiet(&mut ui, icon::FOLDER_OPEN, "Показать в папке").clicked() {
        *act = Some(Act::Folder);
    }
    if theme::quiet(&mut ui, icon::DOWNLOAD_SIMPLE, "Сохранить как").clicked() {
        *act = Some(Act::Save);
    }
    if theme::copy(&mut ui, "Скопировать картинку") {
        *act = Some(Act::Copy);
    }
    let back = ui.min_rect().expand(4.);
    ui.painter().set(under, RectShape::filled(back, CornerRadius::same(10), theme::c().raised));
    close
}
