//! Длинные задачи: помощник идёт к цели, пока она не достигнута.
use super::*;

const CHAIN: [&str; 20] = [
    "amber", "birch", "cobalt", "dune", "ember", "fjord", "grove", "harbor", "indigo", "jasper",
    "kelp", "lagoon", "maple", "nectar", "onyx", "pebble", "quartz", "raven", "saffron", "tundra",
];

fn review(n: usize, good: bool) -> String {
    let what = ["чайник", "рюкзак", "настольная лампа", "кофемолка", "складной стул", "плед", "фонарь"][n % 7];
    let story = [
        "Искал такую вещь почти месяц, перечитал кучу обзоров и в итоге заказал с доставкой на дом.",
        "Брал в подарок сестре, но перед этим неделю пользовался сам, чтобы понять, что это такое.",
        "Старая вещь прослужила восемь лет, поэтому сравнивать мне есть с чем. Курьер приехал вовремя.",
    ][n % 3];
    let verdict = if good {
        [
            "Работает отлично, сделано на совесть, ни разу не подвело. Очень доволен, всем советую.",
            "Лучшая покупка за год: удобно, красиво и прочно. Уже заказал вторую такую же для родителей.",
            "Всё понравилось, качество прекрасное, радуюсь каждый день. Спасибо магазину!",
        ][n / 3 % 3]
    } else {
        [
            "Сломалось на второй день, продавец не отвечает, деньги не вернули. Никому не советую.",
            "Ужасное качество: воняет пластиком, всё шатается. Жалею о покупке, выкинул через неделю.",
            "Полное разочарование. Пришло с трещиной, работает через раз, поддержка нагрубила.",
        ][n / 3 % 3]
    };
    format!("Отзыв. Товар: {what}.\n{story}\n{verdict}\n")
}

/// Какой отзыв читать следующим, написано только в самом отзыве, поэтому разом их не обработать.
fn reviews(folder: &std::path::Path) -> Vec<(&'static str, bool)> {
    std::fs::create_dir_all(folder).unwrap();
    let kinds: Vec<_> = CHAIN.iter().enumerate().map(|(i, name)| (*name, i * 7 % 5 < 3)).collect();
    for (i, (name, good)) in kinds.iter().enumerate() {
        let next = match CHAIN.get(i + 1) {
            Some(next) => format!("Следующий отзыв: {next}.txt\n"),
            None => "Это последний отзыв.\n".into(),
        };
        std::fs::write(folder.join(format!("{name}.txt")), review(i, *good) + &next).unwrap();
        for extra in ["old", "copy"] {
            let text = review(i + 5, i % 2 == 0) + "Этот отзыв не из цепочки.\n";
            std::fs::write(folder.join(format!("{extra}-{name}.txt")), text).unwrap();
        }
    }
    kinds
}

#[test]
#[ignore = "Interactive Windows. Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn long_task_with_a_real_model() {
    if skipped("long") {
        return;
    }
    let mut b = real(Mode::Auto);
    let work = b.dir.join("work");
    let kinds = reviews(&work.join("reviews"));
    let spent = b.perform_within(
        "В папке reviews лежат отзывы. Начни с amber.txt: в конце каждого отзыва написано, какой читать \
         следующим. Пройди всю цепочку до последнего отзыва, читай по одному. Для каждого отзыва из цепочки \
         создай в папке results файл с тем же именем, внутри одно слово: хороший или плохой. В конце создай \
         results/total.txt и напиши в нём, сколько было хороших и сколько плохих.",
        2700,
    );
    let read = |name: &str| std::fs::read_to_string(work.join("results").join(format!("{name}.txt"))).unwrap_or_default().to_lowercase();
    let right = kinds.iter().filter(|(name, good)| {
        let text = read(name);
        text.contains("хорош") == *good && text.contains("плох") != *good
    });
    let right = right.count();
    let total = read("total");
    let good = kinds.iter().filter(|(_, good)| *good).count();
    let numbers: Vec<usize> = total.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
    let counted = numbers.contains(&good) && numbers.contains(&(kinds.len() - good));
    let files = std::fs::read_dir(work.join("results")).map_or(0, |dir| dir.count());
    let actions = b.results().len();
    println!("ИТОГ длинная задача: верно {right} из {}, подсчёт {counted} ({total:?}), файлов {files}, действий {actions}, {spent}", kinds.len());
    println!("Последний ответ: {:?}", b.chat.messages.last().map(|m| (&m.content, &m.notice)));
    assert!(right == kinds.len() && counted && files == kinds.len() + 1);
    assert!(actions > 30, "задача оказалась слишком короткой");
}
