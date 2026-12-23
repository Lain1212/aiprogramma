//! Как найти и запустить программу сервера. `npx` и похожие — это `.cmd`, их ищут так же, как сама Windows.
use anyhow::{Context, Result, bail};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
};

const WINDOWS: [&str; 4] = ["com", "exe", "bat", "cmd"];

/// Полный путь к программе. С полным путём Rust сам безопасно передаёт аргументы файлам `.cmd`.
pub fn find(name: &str, path: &OsStr, endings: &[&str]) -> Option<PathBuf> {
    let own = Path::new(name);
    let ending = own.extension().map(|x| x.to_string_lossy().to_lowercase());
    let whole = endings.is_empty() || ending.is_some_and(|x| endings.contains(&x.as_str()));
    let names: Vec<_> = match whole {
        true => vec![name.to_owned()],
        false => endings.iter().map(|ending| format!("{name}.{ending}")).collect(),
    };
    let folders: Vec<_> = match own.components().count() {
        1 => std::env::split_paths(path).filter(|dir| dir.is_absolute()).collect(),
        _ => vec![PathBuf::new()],
    };
    let mut files = folders.iter().flat_map(|dir| names.iter().map(|name| dir.join(name)));
    files.find(|file| file.is_file())
}

pub fn command(name: &str, args: &[String]) -> Result<Command> {
    let (name, args) = unwrap(name, args);
    let path = crate::platform::search_path();
    let endings = if cfg!(windows) { &WINDOWS[..] } else { &[] };
    let file = find(name, &path, endings).with_context(|| missing(name))?;
    let mut command = Command::new(file);
    command.args(args).env("PATH", path).current_dir(crate::paths::home());
    Ok(command)
}

/// В инструкциях для Windows пишут `cmd /c npx …`. Обёртка не нужна и мешает понять, чего не хватает.
fn unwrap<'a>(name: &'a str, args: &'a [String]) -> (&'a str, &'a [String]) {
    let shell = Path::new(name).file_stem().is_some_and(|stem| stem.eq_ignore_ascii_case("cmd"));
    match args {
        [key, inner, rest @ ..] if shell && key.eq_ignore_ascii_case("/c") => (inner.as_str(), rest),
        _ => (name, args),
    }
}

fn missing(name: &str) -> String {
    let stem = Path::new(name).file_stem().map(|stem| stem.to_string_lossy().to_lowercase());
    let need = match stem.as_deref().unwrap_or_default() {
        "npx" | "npm" | "node" | "pnpm" | "yarn" => ("Node.js", "nodejs.org"),
        "uvx" | "uv" => ("uv", "docs.astral.sh/uv"),
        "python" | "python3" | "py" | "pip" | "pipx" => ("Python", "python.org"),
        "docker" => ("Docker", "docker.com"),
        "bun" | "bunx" => ("Bun", "bun.sh"),
        "deno" => ("Deno", "deno.com"),
        "dotnet" | "dnx" => (".NET", "dotnet.microsoft.com"),
        _ if name.contains("YOUR_") => {
            return format!("В настройках сервера осталась заготовка. Замените её на своё: {name}");
        }
        _ => {
            return format!("Не нашлась программа {name}. Проверьте, что она установлена, или укажите полный путь");
        }
    };
    let (what, from) = need;
    format!("На компьютере нет {what}, а сервер запускается через {name}. Установите {what} с сайта {from} и включите сервер ещё раз")
}

/// Ставит на место `${ИМЯ}`, `${ИМЯ:-запасное}` и `${env:ИМЯ}`.
pub fn fill(text: &str, own: &dyn Fn(&str) -> Option<OsString>) -> Result<String> {
    let mut parts = text.split("${");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (inside, rest) = part.split_once('}').context("В настройках сервера не закрыта скобка ${")?;
        let (name, spare) = inside.split_once(":-").map_or((inside, None), |(name, x)| (name, Some(x)));
        let known = own(name.strip_prefix("env:").unwrap_or(name));
        match (known.map(|value| value.to_string_lossy().into_owned()), spare) {
            (Some(value), _) => out.push_str(&value),
            (None, Some(spare)) => out.push_str(spare),
            (None, None) => bail!("Впишите своё значение вместо ${{{inside}}} в настройках сервера"),
        }
        out.push_str(rest);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn programs_are_found_the_way_windows_does_it() {
        let dir = std::env::temp_dir().join(format!("Программы {}", uuid::Uuid::new_v4()));
        let (first, second) = (dir.join("a"), dir.join("b"));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        for file in [first.join("npx"), first.join("npx.ps1"), second.join("npx.cmd"), second.join("uvx.exe")] {
            fs::write(file, "").unwrap();
        }
        let path = std::env::join_paths([&first, &second]).unwrap();
        // Файл без расширения рядом с npx.cmd — это скрипт для Linux, Windows его не запустит.
        assert_eq!(find("npx", &path, &WINDOWS), Some(second.join("npx.cmd")));
        assert_eq!(find("npx.cmd", &path, &WINDOWS), Some(second.join("npx.cmd")));
        assert_eq!(find("npx", &path, &[]), Some(first.join("npx")));
        assert_eq!(find("node", &path, &WINDOWS), None);
        let whole = second.join("uvx");
        assert_eq!(find(whole.to_str().unwrap(), OsStr::new(""), &WINDOWS), Some(second.join("uvx.exe")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_program_is_explained() {
        let args = ["/c", "npx", "-y", "server"].map(String::from);
        assert_eq!(unwrap("cmd", &args), ("npx", &args[2..]));
        assert_eq!(unwrap("C:/Windows/cmd.exe", &args).0, "npx");
        assert_eq!(unwrap("npx", &args[2..]), ("npx", &args[2..]));
        assert!(missing("npx").contains("нет Node.js") && missing("C:/bin/uvx.exe").contains("нет uv,"));
        assert!(missing("C:/Users/YOUR_USERNAME/server.exe").contains("заготовка"));
        assert!(command("нет-такой-программы", &[]).unwrap_err().to_string().contains("полный путь"));
    }

    #[test]
    fn places_for_values_are_filled() {
        let own = |name: &str| (name == "KEY").then(|| OsString::from("тайна"));
        assert_eq!(fill("Bearer ${KEY} и ${env:KEY}", &own).unwrap(), "Bearer тайна и тайна");
        assert_eq!(fill("${NO:-порт}/a$b", &own).unwrap(), "порт/a$b");
        assert!(fill("${input:token}", &own).unwrap_err().to_string().contains("${input:token}"));
        assert!(fill("${KEY", &own).is_err());
    }
}
