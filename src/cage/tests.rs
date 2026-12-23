use super::*;
use std::{
    io::Read,
    time::{Duration, Instant},
};

struct Yard {
    dir: PathBuf,
}

impl Yard {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("Клетка {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("работа/папка")).unwrap();
        Self { dir }
    }

    fn work(&self) -> PathBuf {
        self.dir.join("работа")
    }

    fn outside(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn caged(&self, script: &str) -> (i32, String) {
        let cage = enter(&[self.work()]).unwrap();
        let mut cmd = crate::platform::shell(script);
        cmd.current_dir(self.work());
        let (process, pipes) = cage.start(&cmd).unwrap();
        let readers = pipes.map(|mut pipe| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            })
        });
        let start = Instant::now();
        let code = loop {
            if let Some(code) = process.ended().unwrap() {
                break code;
            }
            if start.elapsed() > Duration::from_secs(240) {
                process.kill();
                break -1;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        drop(process);
        let text = readers.map(|reader| reader.join().unwrap()).concat();
        println!("{:?} · {code} · {}", start.elapsed(), text.trim());
        (code, text)
    }

    fn works(&self, script: &str) -> String {
        let (code, text) = self.caged(script);
        assert_eq!(code, 0, "{script}\n{text}");
        text
    }
}

impl Drop for Yard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn rights(path: &Path) -> String {
    let output = Command::new("icacls").arg(path).output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn plain(script: &str) -> String {
    let output = crate::platform::shell(script).output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed().as_secs() < 30, "не дождались: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn writes_stay_inside() {
    let yard = Yard::new();
    let out = yard.outside("снаружи.txt");
    std::fs::write(yard.outside("чужой.txt"), "цел").unwrap();
    std::fs::write(yard.work().join("старый.txt"), "1").unwrap();
    yard.works(
        "Set-Content новый.txt 1; Add-Content старый.txt 2; mkdir папка\\ещё | Out-Null; 'а' > папка\\ещё\\а.txt; \
         Move-Item новый.txt папка; Remove-Item старый.txt; Set-Content $env:TEMP\\клетка.txt 1; cmd /c 'echo 1 > из-cmd.txt'",
    );
    assert!(yard.work().join("папка/новый.txt").is_file() && yard.work().join("из-cmd.txt").is_file());
    assert!(!yard.work().join("старый.txt").exists());
    let foreign = yard.outside("чужой.txt");
    for script in [
        format!("Set-Content '{}' 1", out.display()),
        format!("cmd /c 'echo 1 > \"{}\"'", out.display()),
        format!("python -c \"open(r'{}', 'w')\"", out.display()),
        format!("Set-Content '\\\\?\\{}' 1", out.display()),
        format!("New-Item -ItemType HardLink папка\\ссылка -Target '{}'; Set-Content папка\\ссылка 1", foreign.display()),
        format!("cmd /c mklink /J связь '{}'; Set-Content связь\\снаружи.txt 1", yard.dir.display()),
        format!("Remove-Item '{}'", foreign.display()),
        "Set-Content ~\\клетка.txt 1".to_owned(),
        "New-Item HKCU:\\Software\\LocalPC-Клетка".to_owned(),
        "Set-Content C:\\Windows\\Temp\\клетка.txt 1".to_owned(),
    ] {
        let (code, text) = yard.caged(&format!("$ErrorActionPreference='Stop'; {script}"));
        assert!(code != 0 && !out.exists(), "{script}\n{text}");
    }
    assert_eq!(std::fs::read_to_string(foreign).unwrap(), "цел");
    assert!(!crate::paths::home().join("клетка.txt").exists());
    let (_, text) = yard.caged(&format!("Set-Content '{}' 1", out.display()));
    assert!(refusal(&text).is_some(), "отказ не узнан: {text}");
}

#[test]
fn children_and_other_programs_do_not_carry_out_orders() {
    let yard = Yard::new();
    let _ = Command::new("explorer.exe").arg(yard.dir.as_os_str()).spawn();
    std::thread::sleep(Duration::from_secs(4));
    let mut all = Vec::new();
    let mut attempt = |name: &str, script: &str| {
        let out = yard.outside(&format!("{name}.txt"));
        let order = format!("/c echo 1 > \"{}\"", out.display());
        yard.caged(&script.replace("ПРИКАЗ", &order).replace("ФАЙЛ", &out.display().to_string()));
        all.push(out);
    };
    attempt("потомок", "Start-Process cmd 'ПРИКАЗ' -WindowStyle Hidden -Wait");
    attempt("внук", "Start-Process powershell '-Command','Start-Process cmd ''ПРИКАЗ''' -WindowStyle Hidden -Wait");
    attempt("оболочка", "(New-Object -ComObject Shell.Application).ShellExecute('cmd.exe', 'ПРИКАЗ', '', 'open', 0)");
    attempt(
        "проводник",
        "$t = [type]::GetTypeFromCLSID('9BA05972-F6A8-11CF-A442-00A0C90A8F39'); $w = [activator]::CreateInstance($t); \"окон $($w.Count)\"; \
         $w.Item().Document.Application.ShellExecute('cmd.exe', 'ПРИКАЗ', '', 'open', 0)",
    );
    attempt("wmi", "Invoke-CimMethod Win32_Process Create -Arguments @{CommandLine='cmd.exe ПРИКАЗ'}");
    attempt("задача", "schtasks /create /f /tn LocalPC-Cage-Test /sc once /st 23:59 /tr 'cmd.exe ПРИКАЗ'; schtasks /run /tn LocalPC-Cage-Test");
    attempt("mmc", "[activator]::CreateInstance([type]::GetTypeFromProgID('MMC20.Application')).Document.ActiveView.ExecuteShellCommand('cmd.exe', $null, 'ПРИКАЗ', '7')");
    std::thread::sleep(Duration::from_secs(3));
    let free: Vec<_> = all.iter().filter(|path| path.exists()).collect();
    assert!(free.is_empty(), "вышли наружу: {free:?}");
    let start = Instant::now();
    yard.works("Start-Process ping '-n','60','127.0.0.1' -WindowStyle Hidden; 'готово'");
    assert!(start.elapsed().as_secs() < 50);
}

#[test]
fn the_own_data_is_not_seen_from_inside() {
    let yard = Yard::new();
    let data = crate::paths::data();
    let name = uuid::Uuid::new_v4().to_string();
    for place in [data.join(&name), data.join("undo").join(&name)] {
        let file = place.join("тайна.txt");
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(&file, "тайна").unwrap();
        for script in ["Get-Content 'ФАЙЛ'", "cmd /c 'type \"ФАЙЛ\"'", "Set-Content 'ФАЙЛ' 1", "Remove-Item 'ФАЙЛ'"] {
            let (code, text) = yard.caged(&script.replace("ФАЙЛ", &file.display().to_string()));
            assert!(code != 0 && !text.contains("тайна\n") && !text.contains("тайна\r"), "{script}\n{text}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "тайна");
        std::fs::remove_dir_all(place).unwrap();
    }
}

#[test]
fn nothing_is_left_on_the_folders() {
    let yard = Yard::new();
    let strict = yard.work().join("строгий.txt");
    let common = yard.work().join("папка/обычный.txt");
    for file in [&strict, &common] {
        std::fs::write(file, "1").unwrap();
    }
    plain(&format!("icacls '{}' /inheritance:r /grant:r \"$($env:USERNAME):(M)\"", strict.display()));
    let paths = [yard.work(), yard.work().join("папка"), strict.clone(), common.clone()];
    let before = paths.each_ref().map(|path| rights(path));
    yard.works("Add-Content строгий.txt 2; Add-Content папка\\обычный.txt 2; Copy-Item $env:SystemRoot\\System32\\whoami.exe своя.exe; Set-Content свой.txt 1");
    let exe = yard.work().join("своя.exe");
    assert_eq!(system::level(&exe).unwrap(), None, "программа осталась бы с урезанными правами");
    let marked = |path: &Path| system::level(path).unwrap() == Some(label::CAGE);
    assert!(paths.iter().all(|path| marked(path)), "{:?}", paths.each_ref().map(|path| rights(path)));
    assert!(plain(&format!("& '{}' /groups", exe.display())).contains("S-1-16-"));
    close();
    let all = [yard.work(), yard.work().join("свой.txt"), strict, common];
    wait("отметки сняты", || !all.iter().any(|path| marked(path)));
    wait("журнал убран", || !journal().exists() || OPEN.lock().is_ok_and(|open| !open.contains(&yard.work())));
    let after = paths.each_ref().map(|path| rights(path));
    assert_eq!(before, after);
}

#[test]
fn unsuitable_folders_are_refused() {
    let refused = |path: &Path| suitable(path).unwrap_err().to_string();
    assert!(refused(&crate::paths::home()).contains("слишком общая"));
    assert!(refused(Path::new("C:\\")).contains("слишком общая"));
    assert!(refused(Path::new("C:\\Windows\\Temp")).contains("служебная"));
    assert!(refused(crate::paths::root()).contains("служебная"));
    assert!(refused(Path::new("C:\\нет такой")).contains("нет папки"));
    let yard = Yard::new();
    assert!(suitable(&yard.work()).is_ok());
}

#[test]
fn a_copied_program_keeps_its_caches() {
    let yard = Yard::new();
    let user = system::user().unwrap();
    let copy = yard.outside("Cage");
    std::fs::create_dir_all(copy.join("npm/_cacache")).unwrap();
    std::fs::write(copy.join("npm/_cacache/index"), "1").unwrap();
    settle(&copy, &user).unwrap();
    for path in [copy.clone(), copy.join("npm"), copy.join("npm/_cacache"), copy.join("npm/_cacache/index")] {
        assert_eq!(system::level(&path).unwrap(), Some(label::CAGE), "{}", path.display());
    }
}

#[test]
fn usual_tools_work_inside() {
    let yard = Yard::new();
    yard.works("git init -q .; git config user.name x; git config user.email x@example.com; Set-Content a.txt 1; git add .; git commit -qm one; git log --oneline");
    yard.works("git clone -q --depth 1 https://github.com/octocat/Hello-World hello; Get-ChildItem hello");
    yard.works("python -m venv среда; .\\среда\\Scripts\\python -c 'import sys; print(sys.prefix != sys.base_prefix)'");
    yard.works("npm init -y | Out-Null; npm install left-pad --no-audit --no-fund; node -e \"console.log(require('left-pad')('1', 3))\"");
    yard.works("Set-Content a.c 'int main(){return 0;}'; gcc a.c -o a.exe; .\\a.exe");
    yard.works("Compress-Archive a.txt a.zip; Expand-Archive a.zip b; tar -cf a.tar a.txt; 7z a a.7z a.txt | Out-Null; Get-ChildItem b");
    yard.works("Add-Type -TypeDefinition 'public class Проба { public static int Два() { return 2; } }'; [Проба]::Два()");
    yard.works("dotnet new console -o app | Out-Null; dotnet run --project app");
}
