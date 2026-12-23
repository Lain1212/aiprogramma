//! Номера элементов для модели. Драйвер нумерует окно заново при каждом осмотре: появилась одна строка,
//! и всё ниже сдвинулось. Модель помнит прежние номера и нажала бы не туда, поэтому здесь элемент
//! сохраняет номер, пока окно открыто, а освободившийся номер другому не достаётся.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Столько имён помнится про одно окно. Списки в нём могут листать без конца.
const MANY: usize = 6_000;

/// По чему элемент узнают: внутри чего он, какой он, как подписан и который из таких же.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Name {
    inside: Option<u64>,
    role: String,
    label: String,
    nth: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Numbers {
    known: HashMap<Name, u64>,
    /// Что было в окне в прошлый раз, по порядку.
    last: Vec<(Name, u64)>,
    next: u64,
}

impl Numbers {
    /// Меняет номера элементов на постоянные. Возвращает, какой номер был у каждого до этого.
    pub fn apply(&mut self, elements: &mut [Value], title: &str) -> HashMap<u64, u64> {
        let index = |element: &Value, key: &str| element[key].as_u64();
        let all: HashSet<u64> = elements.iter().filter_map(|e| index(e, "element_index")).collect();
        let mut groups: HashMap<Option<u64>, Vec<usize>> = HashMap::new();
        for (at, element) in elements.iter().enumerate() {
            if index(element, "element_index").is_some() {
                let parent = index(element, "parent_index").filter(|parent| all.contains(parent));
                groups.entry(parent).or_default().push(at);
            }
        }
        let fresh = self.next == 0;
        if fresh {
            self.next = all.iter().max().map_or(0, |last| last + 1);
        }
        let (mut was, mut now) = (HashMap::new(), Vec::new());
        let mut queue = vec![(None, None)];
        // Сначала те, что внутри уже пронумерованных. Остаться может только круг, где родителя не найти.
        while let Some((theirs, inside)) = queue.pop().or_else(|| groups.keys().next().map(|key| (*key, None))) {
            let Some(group) = groups.remove(&theirs) else { continue };
            let names = names(elements, &group, inside, title);
            let numbers = if fresh {
                group.iter().filter_map(|at| index(&elements[*at], "element_index")).collect()
            } else {
                self.recognize(&names)
            };
            for ((at, name), number) in group.into_iter().zip(names).zip(numbers) {
                let old = index(&elements[at], "element_index").unwrap_or_default();
                elements[at]["element_index"] = json!(number);
                if !elements[at]["parent_index"].is_null() {
                    elements[at]["parent_index"] = json!(inside);
                }
                was.insert(number, old);
                queue.push((Some(old), Some(number)));
                now.push((at, name, number));
            }
        }
        // Окно, которое не удалось прочитать, не повод всё забыть.
        if !now.is_empty() {
            now.sort_by_key(|(at, ..)| *at);
            self.last = now.into_iter().map(|(_, name, number)| (name, number)).collect();
            if self.known.len() > MANY {
                self.known.clear();
            }
            self.known.extend(self.last.iter().cloned());
        }
        was
    }

    /// Номера соседей. Если на месте пропавших появилось столько же похожих, это те же элементы
    /// с новой подписью: «В корзину» стала «В корзине».
    fn recognize(&mut self, names: &[Name]) -> Vec<u64> {
        let mut numbers: Vec<Option<u64>> = names.iter().map(|name| self.known.get(name).copied()).collect();
        let kept: HashSet<u64> = numbers.iter().flatten().copied().collect();
        for at in 0..names.len() {
            if numbers[at].is_some() {
                continue;
            }
            let alike = |name: &Name| (name.inside, &name.role) == (names[at].inside, &names[at].role);
            let new: Vec<usize> = (at..names.len()).filter(|i| numbers[*i].is_none() && alike(&names[*i])).collect();
            let lost = self.last.iter().filter(|(name, number)| alike(name) && !kept.contains(number));
            let lost: Vec<_> = lost.cloned().collect();
            let renamed = lost.len() == new.len();
            for (i, at) in new.into_iter().enumerate() {
                numbers[at] = Some(if renamed {
                    let (name, number) = &lost[i];
                    self.known.remove(name);
                    *number
                } else {
                    self.next += 1;
                    self.next - 1
                });
            }
        }
        numbers.into_iter().flatten().collect()
    }
}

fn names(elements: &[Value], group: &[usize], inside: Option<u64>, title: &str) -> Vec<Name> {
    let mut twins: HashMap<(String, String), usize> = HashMap::new();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    group
        .iter()
        .map(|at| {
            let (role, mut label) = (text(&elements[*at]["role"]), text(&elements[*at]["label"]));
            // Заголовок окна меняется от первой же буквы в документе.
            if label == title {
                label.clear();
            }
            let nth = twins.entry((role.clone(), label.clone())).or_default();
            *nth += 1;
            Name { inside, role, label, nth: *nth }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Окно, как его отдаёт драйвер: номера подряд, глубина задаёт родителя.
    fn seen(rows: &[(usize, &str, &str)]) -> Vec<Value> {
        let mut path: Vec<usize> = Vec::new();
        let mut out = Vec::new();
        for (at, (depth, role, label)) in rows.iter().enumerate() {
            path.truncate(*depth);
            out.push(json!({"element_index":at,"role":role,"label":label,"parent_index":path.last()}));
            path.push(at);
        }
        out
    }

    fn look(numbers: &mut Numbers, title: &str, rows: &[(usize, &str, &str)]) -> Vec<(u64, u64)> {
        let mut elements = seen(rows);
        let was = numbers.apply(&mut elements, title);
        let number = |e: &Value| e["element_index"].as_u64().unwrap();
        elements.iter().map(|e| (number(e), was[&number(e)])).collect()
    }

    #[test]
    fn a_new_row_does_not_move_the_rest() {
        let mut numbers = Numbers::default();
        let before = [(0, "Window", "Калькулятор"), (1, "Text", "0"), (1, "Button", "Равно"), (1, "Button", "Обратное")];
        assert_eq!(look(&mut numbers, "Калькулятор", &before), [(0, 0), (1, 1), (2, 2), (3, 3)]);
        let after = [
            (0, "Window", "Калькулятор"),
            (1, "Text", "125 ×"),
            (1, "Text", "0"),
            (1, "Button", "Равно"),
            (1, "Button", "Обратное"),
        ];
        assert_eq!(look(&mut numbers, "Калькулятор", &after), [(0, 0), (4, 1), (1, 2), (2, 3), (3, 4)]);
        assert_eq!(look(&mut numbers, "Калькулятор", &before), [(0, 0), (1, 1), (2, 2), (3, 3)]);
        assert_eq!(look(&mut numbers, "Калькулятор", &after)[1], (4, 1), "вернулась та же строка");
    }

    #[test]
    fn a_freed_number_is_not_given_to_another() {
        let mut numbers = Numbers::default();
        look(&mut numbers, "", &[(0, "MenuItem", "Файл"), (0, "Button", "Да")]);
        assert_eq!(look(&mut numbers, "", &[(0, "MenuItem", "Файл")]), [(0, 0)]);
        assert_eq!(look(&mut numbers, "", &[(0, "MenuItem", "Файл"), (0, "Edit", "Имя")]), [(0, 0), (2, 1)]);
        assert!(look(&mut numbers, "", &[]).is_empty());
        assert_eq!(look(&mut numbers, "", &[(0, "Button", "Да"), (0, "MenuItem", "Файл")]), [(1, 0), (0, 1)]);
    }

    #[test]
    fn a_renamed_element_and_window_stay_the_same() {
        let mut numbers = Numbers::default();
        let page = |title, button| [(0, "Window", title), (1, "Button", button), (2, "Text", "значок"), (1, "Button", "Назад")];
        look(&mut numbers, "Магазин", &page("Магазин", "В корзину"));
        let same = [(0, 0), (1, 1), (2, 2), (3, 3)];
        assert_eq!(look(&mut numbers, "*Магазин", &page("*Магазин", "В корзине")), same);
        assert_eq!(look(&mut numbers, "Магазин", &page("Магазин", "В корзину")), same);
        // Прежняя подпись появилась у нового соседа: номер остаётся у старого.
        look(&mut numbers, "Магазин", &page("Магазин", "В корзине"));
        let two = [(0, "Window", "Магазин"), (1, "Button", "В корзине"), (1, "Button", "В корзину"), (1, "Button", "Назад")];
        assert_eq!(look(&mut numbers, "Магазин", &two), [(0, 0), (1, 1), (4, 2), (3, 3)]);
    }

    #[test]
    fn twins_are_told_apart_by_place() {
        let mut numbers = Numbers::default();
        let list = [(0, "List", "А"), (1, "Button", "Открыть"), (0, "List", "Б"), (1, "Button", "Открыть")];
        look(&mut numbers, "", &list);
        let grown = [(0, "List", "Новый"), (1, "Button", "Открыть"), list[0], list[1], list[2], list[3]];
        assert_eq!(look(&mut numbers, "", &grown), [(4, 0), (5, 1), (0, 2), (1, 3), (2, 4), (3, 5)]);
        let mut round = vec![json!({"element_index":0,"parent_index":1}), json!({"element_index":1,"parent_index":0})];
        assert_eq!(numbers.apply(&mut round, "").len(), 2);
    }
}
