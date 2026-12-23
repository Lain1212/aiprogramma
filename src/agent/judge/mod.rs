//! Судья: что сделает команда PowerShell. Разбирает её сам PowerShell, решает по фактам Rust.
mod calls;
mod cmdlets;
mod facts;
mod parser;
mod programs;
mod tree;
mod value;
mod verdict;

use super::policy::Places;
use anyhow::{Result, bail};
use facts::{Deed, Facts};
use parser::Answer;
pub use parser::warm;
pub use programs::runs;
use std::path::Path;
pub use verdict::{Closed, Level, Opens, Verdict, named};

/// Что сделает команда. Ошибка — команда написана неверно, запускать её незачем.
pub fn weigh(script: &str, dir: &Path, places: &Places) -> Result<Verdict> {
    let unknown = |deed| Ok(verdict::decide(&[deed], dir, places));
    if !cfg!(windows) {
        return unknown(Deed::Unclear("разбирать команды умеет только PowerShell"));
    }
    if value::holed(script) {
        return unknown(Deed::Hidden(facts::TANGLED));
    }
    let tree = match parser::parse(script) {
        Answer::Tree(tree) => tree,
        Answer::Broken(why) => {
            let hint = if why.contains("&&") { ". Вместо && пиши ;" } else { "" };
            bail!("Команда не запускалась, в ней ошибка: {why}{hint}")
        }
        Answer::Silent => return unknown(Deed::Hidden("Проверить эту команду не удалось")),
    };
    let mut nested = |text: &str| match parser::parse(text) {
        Answer::Tree(tree) => Some(tree),
        _ => None,
    };
    let mut facts = Facts::new(dir, &mut nested);
    facts.eval(&tree);
    let deeds = std::mem::take(&mut facts.deeds);
    Ok(verdict::decide(&deeds, dir, places))
}

#[cfg(all(test, windows))]
mod tests;
