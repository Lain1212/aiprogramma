use super::{CATALOG, FILES, Offer, Plugin, Skill, load, matter, scan, servers};
use crate::{progress::Progress, text::clip};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Seek},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use zip::ZipArchive;

const DOWNLOAD: usize = 80_000_000;
const UNPACKED: u64 = 40_000_000;
const COUNT: usize = 3_000;
const FEW: usize = 8;
const FRESH: &str = ".new-";
const OLD: &str = ".old-";
const SKIPPED: [&str; 3] = [".git", ".github", "node_modules"];
const PROGRAMS: [&str; 8] = ["exe", "dll", "msi", "scr", "com", "lnk", "cpl", "sys"];
const VIDEOS: [&str; 3] = ["mp4", "mov", "webm"];

#[derive(Clone, Debug)]
pub struct Order {
    id: String,
    repo: String,
    reference: String,
    path: String,
    offer: Option<Offer>,
}

impl Order {
    pub fn offer(index: usize) -> Self {
        let offer = CATALOG[index];
        Self {
            id: offer.id.into(),
            repo: offer.repo.into(),
            reference: offer.commit.into(),
            path: offer.path.into(),
            offer: Some(offer),
        }
    }

    pub fn link(text: &str) -> Result<Self> {
        let link = text
            .split_whitespace()
            .map(|word| word.trim_matches(['"', '\'', '`', '<', '>', '(', ')', ',', ';', '.']))
            .rfind(|word| word.contains('/') && !word.starts_with('/'))
            .context("Здесь нет ссылки. Нужен адрес вида github.com/автор/плагин")?;
        let link = link.split(['?', '#']).next().unwrap_or(link);
        let mut parts = local(link)?.trim_matches('/').split('/');
        let (owner, repo) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        let kind = parts.next();
        let reference = parts.next().unwrap_or("");
        let mut path: Vec<_> = parts.collect();
        let fits = match kind {
            None => !repo.is_empty(),
            Some("tree") => !reference.is_empty(),
            Some("blob") => path.pop().is_some_and(|name| name.eq_ignore_ascii_case("SKILL.md")),
            Some(_) => false,
        };
        ensure!(fits, "Нужна ссылка на репозиторий, папку в нём или файл SKILL.md");
        let named = [owner, repo].into_iter().chain(kind.map(|_| reference));
        ensure!(
            named.chain(path.iter().copied()).all(plain),
            "В ссылке недопустимые символы. Скопируйте её из адресной строки ещё раз"
        );
        let id: Vec<_> =
            [owner, repo].into_iter().chain(path.last().copied()).map(matter::slug).collect();
        Ok(Self {
            id: id.join("-"),
            repo: format!("{owner}/{repo}"),
            reference: reference.into(),
            path: path.join("/"),
            offer: None,
        })
    }

    pub fn again(plugin: &Plugin) -> Result<Self> {
        match CATALOG.iter().position(|offer| offer.id == plugin.id) {
            Some(index) => Ok(Self::offer(index)),
            None => Ok(Self { id: plugin.id.clone(), ..Self::link(&plugin.source)? }),
        }
    }

    pub fn install(&self, root: &Path, out: &Progress, stop: &AtomicBool) -> Result<PathBuf> {
        let archive = self.download(out, stop)?;
        self.place(root, Cursor::new(archive))
    }

    fn page(&self) -> String {
        let page = format!("https://github.com/{}", self.repo);
        if self.reference.is_empty() {
            return page;
        }
        format!("{page}/tree/{}/{}", self.reference, self.path).trim_end_matches('/').to_owned()
    }

    fn download(&self, out: &Progress, stop: &AtomicBool) -> Result<Vec<u8>> {
        let reference = if self.reference.is_empty() { "HEAD" } else { &self.reference };
        let mut response = reqwest::blocking::Client::builder()
            .user_agent("LocalPC-Agent")
            .timeout(Duration::from_secs(30))
            .build()?
            .get(format!("https://codeload.github.com/{}/zip/{reference}", self.repo))
            .send()
            .map_err(reqwest::Error::without_url)
            .context("Нет связи с GitHub. Проверьте интернет")?;
        match response.status().as_u16() {
            200 => (),
            404 => bail!("На GitHub этого нет: проверьте ссылку. Закрытые репозитории не подходят"),
            403 | 429 => bail!("GitHub просит подождать. Попробуйте через несколько минут"),
            code => bail!("GitHub ответил ошибкой {code}. Попробуйте позже"),
        }
        let (mut bytes, mut chunk, mut shown) = (Vec::new(), vec![0_u8; 64 * 1024], 0);
        loop {
            ensure!(!stop.load(Ordering::Acquire), "Загрузка остановлена");
            let count = response.read(&mut chunk).context("Соединение прервалось")?;
            if count == 0 {
                return Ok(bytes);
            }
            bytes.extend_from_slice(&chunk[..count]);
            ensure!(bytes.len() <= DOWNLOAD, "Репозиторий слишком большой: больше 80 МБ");
            if bytes.len() - shown >= 200_000 {
                shown = bytes.len();
                out.tell(format!("{:.1} МБ", shown as f64 / 1e6), None);
            }
        }
    }

    fn place(&self, root: &Path, archive: impl Read + Seek) -> Result<PathBuf> {
        let mut archive = ZipArchive::new(archive).context("Архив с GitHub повреждён")?;
        let version = commit(archive.comment(), &self.reference);
        fs::create_dir_all(root).with_context(|| format!("Нет доступа к {}", root.display()))?;
        clean(root);
        let fresh = Fresh(root.join(format!("{FRESH}{}", uuid::Uuid::new_v4())));
        let files = fresh.0.join(FILES);
        fs::create_dir_all(&files).context("Не удалось создать папку плагина")?;
        self.unpack(&mut archive, &files, UNPACKED)?;
        let mut skills = scan(&files, &self.id);
        ensure!(
            !skills.is_empty() || !servers::find(&files).is_empty(),
            "Навыков здесь нет: не нашлось ни файла SKILL.md, ни настроек сервера MCP"
        );
        let place = root.join(&self.id);
        let before = load(&place);
        self.switch(&mut skills, before.as_ref());
        let (name, about) = self.title(&files, &skills);
        let plugin = Plugin {
            id: self.id.clone(),
            name,
            about,
            source: self.page(),
            version,
            on: before.is_none_or(|plugin| plugin.on),
            skills,
        };
        plugin.write(&fresh.0)?;
        swap(&fresh.0, &place, &root.join(format!("{OLD}{}", uuid::Uuid::new_v4())))?;
        Ok(place)
    }

    fn unpack(
        &self,
        archive: &mut ZipArchive<impl Read + Seek>,
        to: &Path,
        mut room: u64,
    ) -> Result<()> {
        let mut count = 0;
        for index in 0..archive.len() {
            let mut item = archive.by_index(index).context("Архив с GitHub повреждён")?;
            let Some(inner) = item.enclosed_name().and_then(|name| self.wanted(&name)) else {
                continue;
            };
            if !item.is_file() {
                continue;
            }
            count += 1;
            ensure!(count <= COUNT, "В плагине слишком много файлов: больше {COUNT}");
            let target = to.join(inner);
            fs::create_dir_all(target.parent().context("Нет папки")?)?;
            let mut file = File::create(&target)
                .with_context(|| format!("Не удалось записать {}", target.display()))?;
            let written = io::copy(&mut item.by_ref().take(room + 1), &mut file)
                .context("Не удалось распаковать плагин")?;
            ensure!(written <= room, "Плагин слишком большой: больше 40 МБ");
            room -= written;
        }
        Ok(())
    }

    fn wanted(&self, name: &Path) -> Option<PathBuf> {
        let mut parts: Vec<&str> = Vec::new();
        for part in name.components() {
            let Component::Normal(part) = part else { return None };
            parts.push(part.to_str().filter(|part| portable(part))?);
        }
        let inner = parts.get(1..)?;
        let (last, folders) = inner.split_last()?;
        let extension = last.rsplit_once('.').map_or("", |(_, x)| x).to_ascii_lowercase();
        let useless = PROGRAMS.contains(&extension.as_str())
            || VIDEOS.contains(&extension.as_str())
            || folders.iter().any(|dir| SKIPPED.contains(&dir.to_ascii_lowercase().as_str()));
        let license = folders.is_empty() && last.to_ascii_lowercase().starts_with("license");
        let asked: Vec<_> = self.path.split('/').filter(|part| !part.is_empty()).collect();
        (!useless && (license || folders.starts_with(&asked))).then(|| inner.iter().collect())
    }

    fn switch(&self, skills: &mut [Skill], before: Option<&Plugin>) {
        let few = skills.len() <= FEW;
        for skill in skills {
            let known = before.and_then(|old| old.skills.iter().find(|x| x.name == skill.name));
            skill.on = match (known, &self.offer) {
                (Some(known), _) => known.on,
                (None, Some(offer)) => {
                    offer.start.is_empty() || offer.start.contains(&skill.name.as_str())
                }
                (None, None) => few,
            };
        }
    }

    fn title(&self, files: &Path, skills: &[Skill]) -> (String, String) {
        if let Some(offer) = &self.offer {
            return (offer.name.into(), offer.about.into());
        }
        let own: Value = fs::read(files.join(&self.path).join(".claude-plugin/plugin.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let said = |key: &str, longest: usize| {
            own[key].as_str().map(|text| matter::tidy(text, longest)).filter(|x| !x.is_empty())
        };
        let (name, about) = match skills {
            [only] => (only.name.clone(), only.about.clone()),
            all => {
                let names: Vec<_> = all.iter().map(|skill| skill.name.as_str()).collect();
                let repo = self.repo.rsplit('/').next().unwrap_or(&self.repo);
                let about = if names.is_empty() { "Подключает сервер MCP".into() } else { names.join(", ") };
                (repo.to_owned(), clip(&about, 200))
            }
        };
        (said("name", 60).unwrap_or(name), said("description", 500).unwrap_or(about))
    }
}

fn local(link: &str) -> Result<&str> {
    let bare = link.strip_prefix("https://").or_else(|| link.strip_prefix("http://"));
    let (host, rest) = bare.unwrap_or(link).split_once('/').unwrap_or((link, ""));
    if ["github.com", "www.github.com"].iter().any(|x| host.eq_ignore_ascii_case(x)) {
        return Ok(rest);
    }
    ensure!(
        bare.is_none() && !host.contains(['.', ':', '@']),
        "Плагины ставятся только с github.com"
    );
    Ok(link)
}

fn plain(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn portable(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    let port = stem.strip_prefix("com").or_else(|| stem.strip_prefix("lpt"));
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || port.is_some_and(|n| n.chars().count() == 1 && n.chars().all(char::is_numeric));
    !device
        && !name.ends_with(['.', ' '])
        && !name.contains(['<', '>', ':', '"', '|', '?', '*', '\\'])
        && !name.contains(char::is_control)
}

fn commit(comment: &[u8], reference: &str) -> String {
    [std::str::from_utf8(comment).unwrap_or(""), reference]
        .into_iter()
        .find(|text| text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or("", |text| &text[..7])
        .to_owned()
}

struct Fresh(PathBuf);

impl Drop for Fresh {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clean(root: &Path) {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(FRESH) || name.starts_with(OLD) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn swap(fresh: &Path, place: &Path, old: &Path) -> Result<()> {
    let had = place.exists();
    if had {
        shift(place, old).context("Файлы плагина заняты другой программой. Закройте её и повторите")?;
    }
    if let Err(e) = shift(fresh, place) {
        if had {
            shift(old, place)?;
        }
        return Err(e).context("Не удалось поставить плагин");
    }
    let _ = fs::remove_dir_all(old);
    Ok(())
}

// Антивирус Windows держит только что записанные файлы, и переименование удаётся не сразу.
fn shift(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..20 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{enabled, installed};
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("Плагины {}", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn skill(name: &str) -> String {
        format!("---\nname: {name}\ndescription: Умеет {name}\n---\nДелай {name}.")
    }

    fn zip(files: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            let name = format!("repo-{SHA}/{name}");
            if let Some(target) = content.strip_prefix("-> ") {
                zip.add_symlink(name, target, SimpleFileOptions::default()).unwrap();
            } else {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
        }
        zip.set_comment(SHA);
        zip.finish().unwrap()
    }

    fn names(root: &Path) -> Vec<String> {
        fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn links_are_understood_in_every_usual_form() {
        for (text, id, page) in [
            ("obra/superpowers", "obra-superpowers", "obra/superpowers"),
            (" https://github.com/a/B.c.git ", "a-b-c", "a/B.c"),
            ("github.com/a/b/?tab=readme#top", "a-b", "a/b"),
            ("https://www.GitHub.com/a/b", "a-b", "a/b"),
            ("https://github.com/a/b/tree/main", "a-b", "a/b/tree/main"),
            ("https://github.com/a/b/tree/v1.2/skills/.x/Pdf", "a-b-pdf", "a/b/tree/v1.2/skills/.x/Pdf"),
            ("https://github.com/a/b/blob/main/skills/pdf/SKILL.md", "a-b-pdf", "a/b/tree/main/skills/pdf"),
            ("https://github.com/a/b/blob/main/SKILL.md", "a-b", "a/b/tree/main"),
            ("/plugin marketplace add a/b", "a-b", "a/b"),
            ("npx skills add https://github.com/a/b --skill x", "a-b", "a/b"),
            ("Попробуй плагин «Б» (https://github.com/a/b).", "a-b", "a/b"),
        ] {
            let order = Order::link(text).unwrap();
            assert_eq!((order.id.as_str(), order.page()), (id, format!("https://github.com/{page}")), "{text}");
            let again = Order::link(&order.page()).unwrap();
            assert_eq!((again.id, again.path), (order.id, order.path), "{text}");
        }
        for bad in [
            "",
            "superpowers",
            "/plugin install pdf",
            "https://gitlab.com/a/b",
            "gitlab.com/a/b",
            "git@github.com:a/b.git",
            "https://github.com/a",
            "https://github.com/a/b/issues/1",
            "https://github.com/a/b/tree/",
            "https://github.com/a/b/blob/main/README.md",
            "https://github.com/a/b/tree/main/../../c",
            "a/..",
            "a/b%2f..",
            "https://github.com.evil.example/a/b",
        ] {
            assert!(Order::link(bad).is_err(), "{bad}");
        }
        let other = Order::link("https://gitlab.com/a/b").unwrap_err().to_string();
        assert!(other.contains("только с github.com"));
    }

    #[test]
    fn only_useful_and_safe_files_are_unpacked() {
        let temp = Temp::new();
        let order = Order::link("https://github.com/a/repo/tree/main/skills/pdf").unwrap();
        let archive = zip(&[
            ("LICENSE", "MIT"),
            ("README.md", "лишнее"),
            ("skills/pdf/SKILL.md", skill("pdf").as_str()),
            ("skills/pdf/scripts/run.py", "print(1)"),
            ("skills/pdf/../../../../вне.txt", "вне"),
            ("skills/pdf/../pdf/обход.md", "вне"),
            ("skills/pdf/link", "-> /etc/passwd"),
            ("skills/pdf/tool.EXE", "MZ"),
            ("skills/pdf/demo.mp4", "видео"),
            ("skills/pdf/con.md", "устройство"),
            ("skills/pdf/lpt1", "устройство"),
            ("skills/pdf/a:b.md", "поток"),
            ("skills/pdf/точка.", "точка"),
            ("skills/pdf/node_modules/x.js", "чужое"),
            ("skills/pdf/.git/config", "чужое"),
            ("skills/pdf-extra/SKILL.md", skill("extra").as_str()),
        ]);
        let place = order.place(&temp.0, archive).unwrap();
        let files: Vec<_> = crate::plugins::walk(&place)
            .iter()
            .map(|p| p.strip_prefix(&place).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            files,
            [
                "plugin.json",
                "files/LICENSE",
                "files/skills/pdf/SKILL.md",
                "files/skills/pdf/scripts/run.py",
            ]
        );
        assert!(!temp.0.parent().unwrap().join("вне.txt").exists());
        let found = installed(&temp.0);
        let [plugin] = &found[..] else { panic!("{found:?}") };
        assert_eq!((plugin.id.as_str(), plugin.name.as_str()), ("a-repo-pdf", "pdf"));
        assert_eq!((plugin.about.as_str(), plugin.version.as_str()), ("Умеет pdf", &SHA[..7]));
        assert_eq!(plugin.source, "https://github.com/a/repo/tree/main/skills/pdf");
        assert!(plugin.on && plugin.skills[0].on && !plugin.outdated());
        assert_eq!(names(&temp.0), ["a-repo-pdf"]);
    }

    #[test]
    fn too_big_and_empty_plugins_leave_nothing_behind() {
        let temp = Temp::new();
        fs::create_dir_all(&temp.0).unwrap();
        let order = Order::link("a/repo").unwrap();
        let mut archive = ZipArchive::new(zip(&[("a.md", "12345"), ("b.md", "12345")])).unwrap();
        let big = order.unpack(&mut archive, &temp.0.join(".new-1"), 9).unwrap_err();
        assert!(big.to_string().contains("слишком большой"));
        order.unpack(&mut archive, &temp.0.join(".new-1"), 10).unwrap();
        let empty = order.place(&temp.0, zip(&[("README.md", "нет")])).unwrap_err();
        assert!(empty.to_string().contains("Навыков здесь нет"));
        assert!(order.place(&temp.0, Cursor::new(b"not a zip".to_vec())).is_err());
        assert!(names(&temp.0).is_empty(), "{:?}", names(&temp.0));
    }

    #[test]
    fn updating_keeps_the_switches() {
        let temp = Temp::new();
        let order = Order::link("a/repo").unwrap();
        let (one, two, three) = (skill("one"), skill("two"), skill("three"));
        let files = [
            ("skills/one/SKILL.md", one.as_str()),
            ("skills/two/SKILL.md", two.as_str()),
            ("skills/two/old.md", "старое"),
        ];
        order.place(&temp.0, zip(&files)).unwrap();
        let mut plugin = installed(&temp.0).remove(0);
        assert_eq!((plugin.name.as_str(), plugin.about.as_str()), ("repo", "one, two"));
        plugin.on = false;
        plugin.skills[1].on = false;
        plugin.save(&temp.0).unwrap();
        fs::create_dir(temp.0.join(".old-1")).unwrap();
        let files = [files[0], files[1], ("skills/three/SKILL.md", three.as_str())];
        let again = Order::again(&plugin).unwrap();
        assert_eq!(again.id, order.id);
        again.place(&temp.0, zip(&files)).unwrap();
        let plugin = installed(&temp.0).remove(0);
        let switches: Vec<_> = plugin.skills.iter().map(|s| (s.name.as_str(), s.on)).collect();
        assert_eq!(switches, [("one", true), ("three", true), ("two", false)]);
        assert!(!plugin.on && enabled(&[plugin]).is_empty());
        assert!(!temp.0.join("a-repo/files/skills/two/old.md").exists());
        assert_eq!(names(&temp.0), ["a-repo"]);
    }

    #[test]
    fn a_big_plugin_starts_with_a_few_skills() {
        let temp = Temp::new();
        let many: Vec<_> = (0..9)
            .map(|i| (format!("skills/s{i}/SKILL.md"), skill(&format!("s{i}"))))
            .chain([("skills/unity-clean-code/SKILL.md".into(), skill("unity-clean-code"))])
            .collect();
        let many: Vec<_> = many.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
        let unity = CATALOG.iter().position(|offer| offer.id == "unity").unwrap();
        let on = |order: Order| {
            let place = order.place(&temp.0, zip(&many)).unwrap();
            let plugin = load(&place).unwrap();
            enabled(&[plugin]).into_iter().map(|skill| skill.name).collect::<Vec<_>>()
        };
        assert!(on(Order::link("a/b").unwrap()).is_empty());
        assert_eq!(on(Order::offer(unity)), ["unity-clean-code"]);
        let mut plugin = load(&temp.0.join("unity")).unwrap();
        assert_eq!((plugin.name.as_str(), plugin.version.as_str()), ("Unity", &SHA[..7]));
        assert!(plugin.outdated());
        plugin.version = CATALOG[unity].commit[..7].into();
        assert!(!plugin.outdated());
        assert_eq!(Order::again(&plugin).unwrap().reference, CATALOG[unity].commit);
    }

    #[test]
    fn servers_of_a_plugin_are_found_but_not_trusted() {
        let temp = Temp::new();
        let card = r#"{"name":"Юнити","mcpServers":["./.mcp.json","config/more.json","../../вне.json",{"c":{"command":"node"}}]}"#;
        let files = [
            (".claude-plugin/plugin.json", card),
            (".mcp.json", r#"{"mcpServers":{"a":{"command":"npx"}}}"#),
            ("config/more.json", r#"{"b":{"url":"http://localhost:1/mcp"}}"#),
        ];
        Order::link("a/repo").unwrap().place(&temp.0, zip(&files)).unwrap();
        let mut plugins = installed(&temp.0);
        assert!(plugins[0].skills.is_empty() && plugins[0].about == "Подключает сервер MCP");
        let found = crate::plugins::servers(&plugins, &temp.0);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().all(|one| one.title == "Юнити" && one.root == temp.0.join("a-repo/files")));
        let servers = crate::mcp::Servers::open(&temp.0.join("data"), std::sync::Arc::new(|| ()));
        servers.offered(found);
        let list = servers.list();
        let names: Vec<_> = list.iter().map(|view| (view.name.as_str(), view.on)).collect();
        assert_eq!(names, [("a", false), ("b", false), ("c", false)]);
        plugins[0].on = false;
        assert!(crate::plugins::servers(&plugins, &temp.0).is_empty());
    }

    #[test]
    fn a_plugin_describes_itself() {
        let temp = Temp::new();
        let card = r#"{"name":"Мой плагин","description":"Делает\nвсё"}"#;
        let command = "---\ndescription: Проверить код\n---\nПроверь $ARGUMENTS";
        let place = Order::link("a/repo")
            .unwrap()
            .place(
                &temp.0,
                zip(&[
                    (".claude-plugin/plugin.json", card),
                    ("SKILL.md", "Просто\nтекст.\n\nДальше."),
                    (".claude/skills/One/SKILL.md", skill("One").as_str()),
                    ("skills/one/SKILL.md", skill("one").as_str()),
                    ("commands/git/review.md", command),
                    ("commands/README.md", "без описания"),
                    ("docs/review.md", command),
                ]),
            )
            .unwrap();
        let plugin = load(&place).unwrap();
        assert_eq!((plugin.name.as_str(), plugin.about.as_str()), ("Мой плагин", "Делает всё"));
        let found: Vec<_> = plugin.skills.iter().map(|s| (s.name.as_str(), s.about.as_str())).collect();
        assert_eq!(
            found,
            [("a-repo", "Просто текст."), ("one", "Умеет one"), ("review", "Проверить код")]
        );
        assert!(plugin.skills[1].path.starts_with(place.join("files/skills")));
        assert!(plugin.skills[2].read().unwrap().contains("$ARGUMENTS в тексте"));
    }

    #[test]
    #[ignore = "Downloads a plugin from GitHub"]
    fn live_plugin() {
        let temp = Temp::new();
        let (out, events) = Progress::channel(|| ());
        let place = Order::offer(0).install(&temp.0, &out, &AtomicBool::new(false)).unwrap();
        let plugin = load(&place).unwrap();
        println!("{plugin:?}\nсообщений о ходе загрузки: {}", events.try_iter().count());
        assert!(!plugin.outdated() && plugin.version.len() == 7);
        let text = enabled(&[plugin])[0].read().unwrap();
        println!("{text}");
        assert!(text.contains("frontend-design") && text.contains("Инструкция:"));
    }
}
