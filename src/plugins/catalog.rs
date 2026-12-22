#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub needs: &'static str,
    pub(super) repo: &'static str,
    pub(super) commit: &'static str,
    pub(super) path: &'static str,
    pub(super) start: &'static [&'static str],
}

const ANTHROPIC: (&str, &str) = ("anthropics/skills", "c82f95bc9d46711013adb11f692bcd915f559ce0");
const SUPERPOWERS: (&str, &str) =
    ("obra/superpowers", "522986dabe61efd8bee711a6ffe30df679cf6195");
const OPENAI: (&str, &str) = ("openai/skills", "49f948faa9258a0c61caceaf225e179651397431");
const UNITY: (&str, &str) =
    ("bilgehandk/Unity-GameDev-Skills", "03f38c8353cbdac87114d49d50267e991648627b");
const BLENDER: (&str, &str) =
    ("EL4CTEO/blender-skills", "164b01d081a3a45920402b527c0dddb4b02a3b14");

pub const CATALOG: [Offer; 9] = [
    Offer {
        id: "sites",
        name: "Красивые сайты",
        about: "Продумывает цвета, шрифты и расположение, чтобы страница не выглядела шаблонной",
        needs: "",
        repo: ANTHROPIC.0,
        commit: ANTHROPIC.1,
        path: "skills/frontend-design",
        start: &[],
    },
    Offer {
        id: "unity",
        name: "Unity",
        about: "Помогает писать код игр на Unity, строить проект, искать тормоза и делать управление приятным",
        needs: "",
        repo: UNITY.0,
        commit: UNITY.1,
        path: "skills",
        start: &[
            "unity-clean-code",
            "unity-performance-profiling",
            "unity-game-feel",
            "unity-project-architecture",
            "game-design-doc",
        ],
    },
    Offer {
        id: "blender",
        name: "Blender",
        about: "Строит модели и материалы в Blender скриптами и готовит их для игр",
        needs: "Нужны Blender 5.2 и Python",
        repo: BLENDER.0,
        commit: BLENDER.1,
        path: "skills",
        start: &[
            "blender-core",
            "blender-hardsurface-modeling",
            "blender-pbr-materials",
            "blender-game-optimization",
            "blender-export-pipelines",
        ],
    },
    Offer {
        id: "excel",
        name: "Таблицы Excel",
        about: "Создаёт и правит таблицы xlsx и csv с формулами, оформлением и графиками",
        needs: "Нужен Python, для пересчёта формул ещё LibreOffice",
        repo: ANTHROPIC.0,
        commit: ANTHROPIC.1,
        path: "skills/xlsx",
        start: &[],
    },
    Offer {
        id: "pdf",
        name: "Документы PDF",
        about: "Достаёт текст и таблицы, соединяет и делит файлы, создаёт PDF и заполняет формы",
        needs: "Нужен Python",
        repo: ANTHROPIC.0,
        commit: ANTHROPIC.1,
        path: "skills/pdf",
        start: &[],
    },
    Offer {
        id: "word",
        name: "Документы Word",
        about: "Создаёт и правит документы docx с заголовками, таблицами и примечаниями",
        needs: "Нужны Node.js и Python",
        repo: ANTHROPIC.0,
        commit: ANTHROPIC.1,
        path: "skills/docx",
        start: &[],
    },
    Offer {
        id: "debugging",
        name: "Поиск причины ошибок",
        about: "Сначала находит, откуда взялась ошибка, и только потом правит код",
        needs: "",
        repo: SUPERPOWERS.0,
        commit: SUPERPOWERS.1,
        path: "skills/systematic-debugging",
        start: &[],
    },
    Offer {
        id: "tests",
        name: "Код с тестами",
        about: "Сначала пишет проверку, потом код, который её проходит",
        needs: "",
        repo: SUPERPOWERS.0,
        commit: SUPERPOWERS.1,
        path: "skills/test-driven-development",
        start: &[],
    },
    Offer {
        id: "security",
        name: "Безопасность кода",
        about: "Ищет уязвимости в проектах на Python, JavaScript, TypeScript и Go и предлагает исправления",
        needs: "",
        repo: OPENAI.0,
        commit: OPENAI.1,
        path: "skills/.curated/security-best-practices",
        start: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_are_pinned_and_never_clash_with_links() {
        for (index, offer) in CATALOG.iter().enumerate() {
            assert!(offer.commit.len() == 40 && offer.commit.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(!offer.id.contains('-'), "{}", offer.id);
            assert!(CATALOG[..index].iter().all(|other| other.id != offer.id));
        }
    }
}
