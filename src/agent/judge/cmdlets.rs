//! Команды PowerShell: что значит каждый параметр. Список сверяется с настоящим PowerShell в тесте.
use std::{collections::HashMap, sync::LazyLock};

const TEXT: &str = include_str!("cmdlets.txt");
const COMMON: &str = "-Verbose/vb -Debug/db ErrorAction/ea WarningAction/wa InformationAction/infa ErrorVariable/ev \
    WarningVariable/wv OutVariable/ov OutBuffer/ob PipelineVariable/pv InformationVariable/iv -WhatIf/wi -Confirm/cf \
    -UseTransaction/usetx";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Data,
    Look,
    Read,
    Write,
    Erase,
    /// Меняет смысл команды так, что её последствий не видно.
    Odd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gives {
    /// Сведения, о которых ничего не известно.
    Data,
    /// То, что пришло по конвейеру.
    Input,
    /// Разбирается отдельно.
    Own,
}

#[derive(Debug)]
pub struct Param {
    pub name: &'static str,
    names: Vec<&'static str>,
    pub switch: bool,
    pub role: Role,
    pub literal: bool,
    pub at: Option<usize>,
    pub piped: bool,
    pub rest: bool,
}

#[derive(Debug)]
pub struct Cmdlet {
    pub name: &'static str,
    pub gives: Gives,
    pub params: Vec<Param>,
}

struct Table {
    aliases: HashMap<String, &'static str>,
    cmdlets: HashMap<String, Cmdlet>,
    common: Vec<Param>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let mut lines = TEXT.lines();
    let pairs = lines.next().unwrap_or("").split(' ').filter_map(|pair| pair.split_once('='));
    let aliases = pairs.map(|(short, full)| (short.to_lowercase(), full)).collect();
    let cmdlets = lines.filter_map(cmdlet).map(|one| (one.name.to_lowercase(), one)).collect();
    Table { aliases, cmdlets, common: COMMON.split_whitespace().map(param).collect() }
});

fn cmdlet(line: &'static str) -> Option<Cmdlet> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    let gives = match words.next()? {
        "own" => Gives::Own,
        "pass" => Gives::Input,
        _ => Gives::Data,
    };
    Some(Cmdlet { name, gives, params: words.map(param).collect() })
}

/// Запись параметра: `-` переключатель, `r: l: w: d: x:` роль, `!` путь без масок, `@0` место, `<` берёт из конвейера, `+` забирает остальное.
fn param(word: &'static str) -> Param {
    let switch = word.starts_with('-');
    let word = word.trim_start_matches('-');
    let role = match word.as_bytes() {
        [b'r', b':' | b'!', ..] => Role::Read,
        [b'l', b':' | b'!', ..] => Role::Look,
        [b'w', b':' | b'!', ..] => Role::Write,
        [b'd', b':' | b'!', ..] => Role::Erase,
        [b'x', b':', ..] => Role::Odd,
        _ => Role::Data,
    };
    let literal = role != Role::Data && word.as_bytes()[1] == b'!';
    let word = if role == Role::Data { word } else { &word[2..] };
    let end = word.find(['@', '<', '+']).unwrap_or(word.len());
    let (names, marks) = word.split_at(end);
    let names: Vec<_> = names.split('/').collect();
    let at = marks.strip_prefix('@').and_then(|at| at.trim_end_matches(['<', '+']).parse().ok());
    let (piped, rest) = (marks.contains('<'), marks.contains('+'));
    Param { name: names[0], names, switch, role, literal, at, piped, rest }
}

impl Cmdlet {
    /// Параметр по имени, второму имени или однозначному началу имени.
    pub fn param(&self, word: &str) -> Option<&Param> {
        let all = || self.params.iter().chain(&TABLE.common);
        let exact = all().find(|param| param.names.iter().any(|name| name.eq_ignore_ascii_case(word)));
        exact.or_else(|| {
            let starts = |name: &&str| name.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word));
            let mut found = all().filter(|param| param.names.iter().any(&starts));
            found.next().filter(|_| found.next().is_none())
        })
    }
}

pub fn find(name: &str) -> Option<&'static Cmdlet> {
    TABLE.cmdlets.get(&name.to_lowercase())
}

pub fn alias(name: &str) -> Option<&'static str> {
    TABLE.aliases.get(&name.to_lowercase()).copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manner {
    Looks,
    Changes,
    Installs,
}

const LOOKS: [&str; 6] = ["get", "test", "find", "show", "measure", "confirm"];
const INSTALLED: [&str; 6] = ["module", "script", "package", "packageprovider", "psresource", "psrepository"];
/// Начало имени предмета. Всё, кроме просмотра, меняет Windows.
const SYSTEM: [&str; 52] = [
    "net", "mp", "disk", "volume", "partition", "physicaldisk", "virtualdisk", "storage", "local", "acl",
    "executionpolicy", "appx", "service", "scheduled", "computer", "timezone", "date", "culture", "win", "pnp",
    "vm", "bitlocker", "tpm", "eventlog", "winevent", "print", "dns", "smb", "hotfix", "pssession", "psremoting",
    "wsman", "cim", "wmi", "authenticode", "certificate", "pfx", "bcd", "boot", "firewall", "hns", "iscsi",
    "mmagent", "odbc", "process", "job", "itemproperty", "kds", "clusters", "counter", "psdrive", "process",
];

/// Что делает команда не из списка, если это видно по её имени.
pub fn manner(name: &str) -> Option<Manner> {
    let name = name.to_lowercase();
    let (verb, noun) = name.split_once('-')?;
    if INSTALLED.contains(&noun) {
        return Some(if LOOKS.contains(&verb) { Manner::Looks } else { Manner::Installs });
    }
    let known = SYSTEM.iter().any(|start| noun.starts_with(start));
    known.then_some(if LOOKS.contains(&verb) { Manner::Looks } else { Manner::Changes })
}

#[cfg(test)]
pub fn every() -> impl Iterator<Item = &'static Cmdlet> {
    TABLE.cmdlets.values()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read() {
        let copy = find("copy-item").unwrap();
        assert_eq!((copy.name, copy.gives), ("Copy-Item", Gives::Own));
        let path = copy.param("lit").unwrap();
        assert_eq!((path.name, path.role, path.literal, path.piped), ("LiteralPath", Role::Read, true, true));
        assert_eq!(copy.param("dest").unwrap().at, Some(1));
        assert!(copy.param("rec").unwrap().switch && copy.param("ea").is_some());
        assert!(copy.param("f").is_none() && copy.param("нет").is_none());
        assert_eq!((alias("GCI"), alias("pwd"), alias("%")), (Some("Get-ChildItem"), Some("Get-Location"), Some("ForEach-Object")));
        assert_eq!(manner("Get-NetAdapter"), Some(Manner::Looks));
        assert_eq!(manner("Set-MpPreference"), Some(Manner::Changes));
        assert_eq!(manner("Install-Module"), Some(Manner::Installs));
        assert_eq!((manner("Get-Мусор"), manner("npm")), (None, None));
    }
}
