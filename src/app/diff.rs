use super::theme;
use egui::{Color32, Frame, Margin, RichText, Ui};

const AROUND: usize = 2;
const SHOWN: usize = 400;
const CELLS: usize = 160_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Same,
    Gone,
    New,
}

#[derive(Debug, Default)]
pub(super) struct Diff {
    lines: Vec<(Side, String)>,
    pub added: usize,
    pub removed: usize,
}

impl Diff {
    pub fn new(old: &str, new: &str) -> Self {
        let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let (a, b) = (&old[head..], &new[head..]);
        let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
        let (a, b) = (&a[..a.len() - tail], &b[..b.len() - tail]);
        let mut lines: Vec<_> = old[..head].iter().map(|l| (Side::Same, *l)).collect();
        lines.extend(middle(a, b));
        lines.extend(old[old.len() - tail..].iter().map(|l| (Side::Same, *l)));
        let count = |side| lines.iter().filter(|(s, _)| *s == side).count();
        Self {
            added: count(Side::New),
            removed: count(Side::Gone),
            lines: lines.into_iter().map(|(side, line)| (side, line.to_owned())).collect(),
        }
    }

    fn near(&self, index: usize) -> bool {
        let from = index.saturating_sub(AROUND);
        let to = (index + AROUND + 1).min(self.lines.len());
        self.lines[from..to].iter().any(|(side, _)| *side != Side::Same)
    }

    pub fn show(&self, ui: &mut Ui) {
        theme::scroll("diff", 340.).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let mut skipped = false;
            let rows = (0..self.lines.len()).filter(|i| self.near(*i));
            let mut last = None;
            for index in rows.take(SHOWN) {
                skipped |= last.is_some_and(|last| last + 1 < index);
                if std::mem::take(&mut skipped) {
                    ui.label(theme::weak("  ⋯").size(12.));
                }
                last = Some(index);
                let (side, text) = &self.lines[index];
                row(ui, *side, text);
            }
            if self.added + self.removed > SHOWN {
                ui.label(theme::weak("  Показано начало").size(12.));
            }
        });
    }

    pub fn counts(&self, ui: &mut Ui) {
        for (count, sign, color) in
            [(self.added, '+', theme::c().good), (self.removed, '−', theme::c().bad)]
        {
            if count > 0 {
                let text = RichText::new(format!("{sign}{count}")).color(color).size(13.);
                theme::caption(ui, text);
            }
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

fn middle<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(Side, &'a str)> {
    let gone = |line: &&'a str| (Side::Gone, *line);
    let new = |line: &&'a str| (Side::New, *line);
    if a.len() * b.len() > CELLS {
        return a.iter().map(gone).chain(b.iter().map(new)).collect();
    }
    let width = b.len() + 1;
    let mut common = vec![0_u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i * width + j] = if a[i] == b[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push((Side::Same, a[i]));
            (i, j) = (i + 1, j + 1);
        } else if common[(i + 1) * width + j] >= common[i * width + j + 1] {
            out.push(gone(&a[i]));
            i += 1;
        } else {
            out.push(new(&b[j]));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(gone));
    out.extend(b[j..].iter().map(new));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(old: &str, new: &str) -> String {
        let sign = |side: &Side| match side {
            Side::Same => ' ',
            Side::Gone => '-',
            Side::New => '+',
        };
        Diff::new(old, new).lines.iter().map(|(side, line)| format!("{}{line}", sign(side))).collect()
    }

    #[test]
    fn only_changed_lines_are_marked() {
        assert_eq!(outline("a\nb\nc", "a\nx\nc"), " a-b+x c");
        assert_eq!(outline("a\nb\nc\nd", "a\nc\nd\ne"), " a-b c d+e");
        assert_eq!(outline("", "a\nb"), "+a+b");
        assert_eq!(outline("a", ""), "-a");
        assert_eq!(outline("a\na", "a"), " a-a");
        let diff = Diff::new("a\nb", "b\nc\nd");
        assert_eq!((diff.added, diff.removed), (2, 1));
    }

    #[test]
    fn huge_changes_do_not_hang() {
        let text = |c: &str| (0..5000).map(|i| format!("{c}{i}\n")).collect::<String>();
        let diff = Diff::new(&text("a"), &text("b"));
        assert_eq!((diff.added, diff.removed), (5000, 5000));
    }
}
