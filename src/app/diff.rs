use super::theme;
use crate::diff::{Diff, Side};
use egui::{Color32, Frame, Margin, RichText, Ui};

pub(super) fn show(ui: &mut Ui, diff: &Diff) {
    theme::scroll("diff", 340.).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        for line in diff.rows() {
            match line {
                Some((side, text)) => row(ui, side, text),
                None => {
                    ui.label(theme::weak("  ⋯").size(12.));
                }
            }
        }
        if diff.cut() {
            ui.label(theme::weak("  Показано начало").size(12.));
        }
    });
}

pub(super) fn counts(ui: &mut Ui, diff: &Diff) {
    for (count, sign, color) in
        [(diff.added, '+', theme::c().good), (diff.removed, '−', theme::c().bad)]
    {
        if count > 0 {
            let text = RichText::new(format!("{sign}{count}")).color(color).size(13.);
            theme::caption(ui, text);
        }
    }
}

fn row(ui: &mut Ui, side: Side, text: &str) {
    let (sign, tint, color) = match side {
        Side::Same => (' ', Color32::TRANSPARENT, theme::c().weak),
        Side::Gone => ('−', theme::c().bad.gamma_multiply(0.16), theme::c().text),
        Side::New => ('+', theme::c().good.gamma_multiply(0.16), theme::c().text),
    };
    Frame::new().fill(tint).inner_margin(Margin::symmetric(8, 1)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let text = format!("{sign} {}", text.replace('\t', "    "));
        ui.label(RichText::new(text).monospace().size(12.5).color(color));
    });
}
