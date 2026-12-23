const AROUND: usize = 2;
const SHOWN: usize = 400;
const CELLS: usize = 160_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Same,
    Gone,
    New,
}

/// Что поменялось в тексте, строка за строкой.
#[derive(Debug, Default)]
pub struct Diff {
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

    /// Изменённые строки и немного вокруг них. Пропуск между кусками — `None`.
    pub fn rows(&self) -> Vec<Option<(Side, &str)>> {
        let mut rows = Vec::new();
        let mut last = None;
        for index in (0..self.lines.len()).filter(|i| self.near(*i)).take(SHOWN) {
            if last.is_some_and(|last| last + 1 < index) {
                rows.push(None);
            }
            last = Some(index);
            let (side, text) = &self.lines[index];
            rows.push(Some((*side, text.as_str())));
        }
        rows
    }

    pub fn cut(&self) -> bool {
        self.added + self.removed > SHOWN
    }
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
        let long = Diff::new("1\n2\n3\n4\n5\n6\n7\n8", "x\n2\n3\n4\n5\n6\n7\ny");
        let sides: Vec<_> = long.rows().iter().map(|row| row.map(|(side, _)| side)).collect();
        use Side::*;
        let near = [Gone, New, Same, Same].map(Some).into_iter().chain([None]);
        let far = [Same, Same, Gone, New].map(Some);
        assert_eq!(sides, near.chain(far).collect::<Vec<_>>());
    }

    #[test]
    fn huge_changes_do_not_hang() {
        let text = |c: &str| (0..5000).map(|i| format!("{c}{i}\n")).collect::<String>();
        let diff = Diff::new(&text("a"), &text("b"));
        assert_eq!((diff.added, diff.removed), (5000, 5000));
    }
}
