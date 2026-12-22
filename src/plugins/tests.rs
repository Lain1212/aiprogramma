use super::*;

fn skill(name: &str, on: bool) -> Skill {
    Skill { name: name.into(), about: String::new(), path: PathBuf::new(), on }
}

fn plugin(id: &str, on: bool, skills: Vec<Skill>) -> Plugin {
    Plugin {
        id: id.into(),
        name: id.into(),
        about: String::new(),
        source: String::new(),
        version: String::new(),
        on,
        skills,
    }
}

#[test]
fn only_switched_on_skills_are_used_and_names_do_not_clash() {
    let all = [
        plugin("a", true, vec![skill("pdf", true), skill("off", false)]),
        plugin("b", false, vec![skill("hidden", true)]),
        plugin("c", true, vec![skill("pdf", true), skill("off", true)]),
    ];
    let names: Vec<_> = enabled(&all).into_iter().map(|skill| skill.name).collect();
    assert_eq!(names, ["pdf", "c:pdf", "off"]);
    assert!(enabled(&[]).is_empty() && installed(Path::new("нет такой папки")).is_empty());
}

#[test]
fn a_long_skill_is_shown_in_part_with_the_place_to_go_on() {
    let dir = std::env::temp_dir().join(format!("Навык {}", uuid::Uuid::new_v4()));
    fs::create_dir_all(dir.join("references")).unwrap();
    for i in 0..45 {
        fs::write(dir.join(format!("references/{i:02}.md")), "").unwrap();
    }
    let path = dir.join("SKILL.md");
    let head = "\u{feff}---\r\nname: long\r\ndescription: Что\r\n---\r\n";
    let body: String = (5..1_000).map(|i| format!("строка {i} {}\r\n", "x".repeat(20))).collect();
    fs::write(&path, format!("{head}{body}")).unwrap();
    let text = Skill { path: path.clone(), ..skill("long", true) }.read().unwrap();
    assert!(text.starts_with("Навык long.") && text.contains(&dir.display().to_string()));
    assert!(text.contains("Bash — run_command") && !text.contains("description:"));
    assert_eq!(text.matches("\n- ").count(), NEARBY + 1);
    assert!(text.contains("и ещё 5") && !text.contains("- SKILL.md"));
    let next: usize = text.rsplit_once("from_line=").unwrap().1.trim_end_matches(']').parse().unwrap();
    assert!(text.contains(&format!("строка {} ", next - 1)));
    assert!(!text.contains(&format!("строка {next} ")));
    fs::write(&path, format!("{head}Коротко.")).unwrap();
    let text = Skill { path: path.clone(), ..skill("long", true) }.read().unwrap();
    assert!(text.ends_with("Инструкция:\nКоротко."));
    fs::remove_dir_all(dir).unwrap();
    assert!(Skill { path, ..skill("long", true) }.read().is_err());
}
