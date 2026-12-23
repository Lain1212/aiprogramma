use super::*;

struct Desk {
    dir: PathBuf,
    journal: Journal,
}

impl Desk {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("Журнал {}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("work")).unwrap();
        Self { journal: Journal::new(dir.join("undo")), dir }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.join("work").join(name)
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap_or_else(|_| "нет".into())
    }

    fn put(&self, task: i64, name: &str, text: &str) -> bool {
        let path = self.at(name);
        let write = || {
            fs::create_dir_all(path.parent().unwrap())?;
            Ok(fs::write(&path, text)?)
        };
        self.journal.trail("чат", task, "просьба").change(Change::Put(&path, text.as_bytes()), write).unwrap()
    }

    fn shift(&self, task: i64, from: &str, to: &str) {
        let (from, to) = (self.at(from), self.at(to));
        let trail = self.journal.trail("чат", task, "просьба");
        trail.change(Change::Move(&from, &to), || relocate(&from, &to)).unwrap();
    }

    fn delete(&self, task: i64, name: &str) {
        let path = self.at(name);
        let trail = self.journal.trail("чат", task, "просьба");
        trail.change(Change::Delete(&path), || Ok(trash::delete(&path)?)).unwrap();
    }

    fn revert(&self, task: i64) -> Report {
        self.journal.revert("чат", task).unwrap()
    }

    fn files(&self, task: i64) -> Vec<Fate> {
        let outlook = self.journal.outlook("чат", task).unwrap();
        outlook.files.into_iter().map(|(_, fate)| fate).collect()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_task_goes_back_as_a_whole() {
    let d = Desk::new();
    fs::write(d.at("a.txt"), "раз").unwrap();
    d.put(1, "a.txt", "два");
    d.put(1, "a.txt", "три");
    d.put(1, "новая/глубже/b.txt", "б");
    d.put(1, "новая/глубже/b.txt", "бб");
    d.put(2, "c.txt", "другая задача");
    assert_eq!((d.files(1), d.journal.latest("чат")), (vec![Fate::Binned, Fate::Rewritten], Some(2)));

    let report = d.revert(1);
    assert!(report.kept.is_empty(), "{report:?}");
    assert_eq!(report.files, [(d.at("новая/глубже/b.txt"), Fate::Binned), (d.at("a.txt"), Fate::Rewritten)]);
    assert_eq!((d.text("a.txt"), d.text("c.txt")), ("раз".into(), "другая задача".into()));
    assert!(!d.at("новая").exists(), "папки, созданные заодно, тоже исчезают");

    // После перезапуска помнится и то, что вернули, и то, что ещё можно вернуть.
    let again = Journal::new(d.dir.join("undo"));
    let outlook = again.outlook("чат", 1).unwrap();
    assert!(outlook.done && outlook.files.is_empty() && outlook.about == "просьба");
    assert_eq!(again.latest("чат"), Some(2));
    assert_eq!(fs::read_dir(d.dir.join("undo/чат/1")).unwrap().count(), 1, "копии больше не нужны");
}

#[test]
fn what_others_changed_is_left_alone() {
    let d = Desk::new();
    fs::write(d.at("a.txt"), "раз").unwrap();
    d.put(1, "a.txt", "два");
    d.put(1, "b.txt", "новый");
    d.put(1, "c.txt", "тоже новый");
    fs::write(d.at("a.txt"), "правка человека").unwrap();
    fs::write(d.at("c.txt"), "дописано человеком").unwrap();
    let report = d.revert(1);
    assert_eq!(report.files, [(d.at("b.txt"), Fate::Binned)]);
    let kept: Vec<_> = report.kept.iter().map(|(path, why)| (path.clone(), why.as_str())).collect();
    assert_eq!(kept, [(d.at("c.txt"), CHANGED), (d.at("a.txt"), CHANGED)]);
    assert_eq!((d.text("a.txt"), d.text("c.txt")), ("правка человека".into(), "дописано человеком".into()));

    fs::write(d.at("a.txt"), "два").unwrap();
    assert_eq!(d.revert(1).files, [(d.at("a.txt"), Fate::Rewritten)]);
    assert_eq!(d.text("a.txt"), "раз");
}

#[test]
fn moved_and_deleted_files_come_home() {
    let d = Desk::new();
    fs::write(d.at("a.txt"), "а").unwrap();
    fs::write(d.at("b.txt"), "б").unwrap();
    d.shift(1, "a.txt", "c.txt");
    d.put(1, "c.txt", "правлено");
    d.delete(1, "b.txt");
    d.put(1, "b.txt", "новый на том же месте");
    d.delete(1, "b.txt");
    let report = d.revert(1);
    assert!(report.kept.is_empty(), "{report:?}");
    assert_eq!((d.text("a.txt"), d.text("b.txt"), d.text("c.txt")), ("а".into(), "б".into(), "нет".into()));

    d.shift(2, "a.txt", "c.txt");
    d.delete(2, "b.txt");
    fs::write(d.at("a.txt"), "чужой").unwrap();
    fs::write(d.at("b.txt"), "чужой").unwrap();
    let report = d.revert(2);
    assert!(report.files.is_empty() && report.kept.iter().all(|(_, why)| why == TAKEN), "{report:?}");
    assert_eq!((d.text("a.txt"), d.text("b.txt"), d.text("c.txt")), ("чужой".into(), "чужой".into(), "а".into()));
}

#[cfg(windows)]
#[test]
fn a_deleted_folder_comes_back_from_the_bin() {
    let d = Desk::new();
    fs::create_dir_all(d.at("альбом/лето")).unwrap();
    fs::write(d.at("альбом/лето/1.txt"), "море").unwrap();
    d.delete(1, "альбом");
    assert!(!d.at("альбом").exists());
    let report = d.revert(1);
    assert_eq!(report.files, [(d.at("альбом"), Fate::Returned)], "{report:?}");
    assert_eq!(d.text("альбом/лето/1.txt"), "море");
    trash::delete(d.at("альбом")).unwrap();
}

#[test]
fn a_crash_between_the_copy_and_the_change_loses_nothing() {
    let d = Desk::new();
    fs::write(d.at("a.txt"), "раз").unwrap();
    let path = d.at("a.txt");
    let trail = d.journal.trail("чат", 1, "просьба");
    // Записали, что будет сделано, и на этом всё оборвалось.
    trail.0.as_ref().unwrap().note(Change::Put(&path, "два".as_bytes())).unwrap();
    let steps = d.dir.join("undo/чат/1").join(STEPS);
    File::options().append(true).open(&steps).unwrap().write_all(b"\n{\"step\":{\"id\"").unwrap();
    let again = Journal::new(d.dir.join("undo"));
    let failed = again.trail("чат", 1, "").change(Change::Put(&path, b"-"), || bail!("нет места"));
    assert_eq!(failed.unwrap_err().to_string(), "нет места");
    again.trail("чат", 1, "").change(Change::Put(&path, "три".as_bytes()), || Ok(fs::write(&path, "три")?)).unwrap();

    let last = Journal::new(d.dir.join("undo"));
    assert_eq!(last.outlook("чат", 1).unwrap().about, "просьба");
    let report = last.revert("чат", 1).unwrap();
    assert!(report.kept.is_empty() && d.text("a.txt") == "раз", "{report:?}");
}

#[test]
fn what_is_erased_for_good_leaves_no_copies() {
    let d = Desk::new();
    fs::create_dir(d.at("тайна")).unwrap();
    for name in ["тайна/a.txt", "b.txt"] {
        fs::write(d.at(name), "раз").unwrap();
        d.put(1, name, "два");
    }
    d.put(2, "b.txt", "три");
    let folder = d.at("тайна");
    let trail = d.journal.trail("чат", 2, "просьба");
    trail.change(Change::Erase(&folder), || Ok(fs::remove_dir_all(&folder)?)).unwrap();
    let again = Journal::new(d.dir.join("undo"));
    for journal in [&d.journal, &again] {
        let outlook = journal.outlook("чат", 2).unwrap();
        assert_eq!((outlook.erased, outlook.lost), (vec![folder.clone()], vec![]));
        assert_eq!(outlook.files, [(d.at("b.txt"), Fate::Rewritten)]);
        assert_eq!((journal.erased("чат"), journal.latest("чат")), (Some(2), Some(2)));
        assert_eq!(journal.outlook("чат", 1).unwrap().files, [(d.at("b.txt"), Fate::Rewritten)]);
    }
    assert_eq!(fs::read_dir(d.dir.join("undo/чат/1")).unwrap().count(), 2, "осталась копия только b.txt");
    assert!(d.revert(2).kept.is_empty() && d.revert(1).kept.is_empty());
    assert_eq!((d.text("b.txt"), d.text("тайна/a.txt")), ("раз".into(), "нет".into()));
}

#[test]
fn a_huge_file_is_not_copied_and_this_is_known() {
    let d = Desk::new();
    let path = d.at("диск.img");
    File::create(&path).unwrap().set_len(LARGEST + 1).unwrap();
    assert!(too_large(&path) && !too_large(&d.at("")));
    assert!(!d.put(1, "диск.img", "коротко"));
    let outlook = d.journal.outlook("чат", 1).unwrap();
    assert_eq!((outlook.files.len(), outlook.lost), (0, vec![path]));
    assert_eq!(d.journal.latest("чат"), None);
}

#[test]
fn old_tasks_and_deleted_chats_leave_no_copies() {
    let d = Desk::new();
    for task in 1..=3 {
        d.put(task, "a.txt", &format!("правка {task}"));
    }
    let long_ago = SystemTime::now() - LIVES - Duration::from_secs(60);
    for task in ["1", "3"] {
        let steps = File::options().write(true).open(d.dir.join("undo/чат").join(task).join(STEPS)).unwrap();
        steps.set_modified(long_ago).unwrap();
    }
    d.journal.tidy();
    assert!(d.journal.outlook("чат", 1).is_none() && d.journal.outlook("чат", 3).is_none());
    assert_eq!(d.journal.latest("чат"), Some(2));
    d.journal.forget("чат");
    assert!(d.journal.latest("чат").is_none() && !d.dir.join("undo/чат").exists());
}
