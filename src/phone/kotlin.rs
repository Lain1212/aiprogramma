//! Переводит [`super::wire`] на Kotlin и следит, чтобы в приложении лежал свежий перевод.
use super::wire;
use serde::Serialize;
use std::{collections::HashSet, fmt::Write};

const FILE: &str = include_str!("../../android/app/src/main/java/app/localpc/data/Wire.kt");
const HEAD: &str = "\
// Создано из src/phone/wire.rs, руками не менять.
// Если проверка нашла разницу, свежий файл лежит в снимках задания Check.
package app.localpc.data

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonClassDiscriminator
";

/// Как тип выглядит на Kotlin.
pub trait Shape {
    fn name() -> String;
    fn blank() -> String;
    fn describe(_: &mut Book) {}
}

macro_rules! plain {
    ($($kind:ty => $name:literal, $blank:literal;)*) => {
        $(impl Shape for $kind {
            fn name() -> String {
                $name.into()
            }

            fn blank() -> String {
                $blank.into()
            }
        })*
    };
}

plain! {
    String => "String", "\"\"";
    bool => "Boolean", "false";
    usize => "Int", "0";
    i64 => "Long", "0";
    u64 => "Long", "0";
    f32 => "Float", "0f";
}

impl<T: Shape> Shape for Option<T> {
    fn name() -> String {
        format!("{}?", T::name())
    }

    fn blank() -> String {
        "null".into()
    }

    fn describe(book: &mut Book) {
        T::describe(book);
    }
}

impl<T: Shape> Shape for Vec<T> {
    fn name() -> String {
        format!("List<{}>", T::name())
    }

    fn blank() -> String {
        "emptyList()".into()
    }

    fn describe(book: &mut Book) {
        T::describe(book);
    }
}

pub struct Field {
    pub notes: &'static [&'static str],
    pub name: &'static str,
    pub kind: String,
    pub blank: String,
}

#[derive(Default)]
pub struct Book {
    known: HashSet<&'static str>,
    text: String,
}

impl Book {
    pub fn new_word(&mut self, name: &'static str) -> bool {
        self.known.insert(name)
    }

    pub fn class(&mut self, about: &[&str], name: &str, fields: &[Field]) {
        self.text.push('\n');
        self.notes("", about);
        self.body("", name, fields, "");
    }

    pub fn choice<T: Serialize>(&mut self, name: &str, variants: &[(&str, T)]) {
        let _ = write!(self.text, "\n@Serializable\nenum class {name} {{\n");
        for (index, (variant, value)) in variants.iter().enumerate() {
            let gap = if index == 0 { "" } else { "\n" };
            let word = serde_json::to_string(value).unwrap();
            let _ = write!(self.text, "{gap}    @SerialName({word})\n    {variant},\n");
        }
        self.text.push_str("}\n");
    }

    pub fn union(
        &mut self,
        about: &[&str],
        name: &str,
        tag: &str,
        variants: &[(&[&str], &str, &[Field])],
    ) {
        self.text.push('\n');
        self.notes("", about);
        let _ = write!(
            self.text,
            "@OptIn(ExperimentalSerializationApi::class)\n@Serializable\n@JsonClassDiscriminator(\"{tag}\")\nsealed interface {name} {{\n"
        );
        for (notes, variant, fields) in variants {
            self.notes("    ", notes);
            let _ = writeln!(self.text, "    @SerialName(\"{}\")", variant.to_lowercase());
            self.body("    ", variant, fields, &format!(" : {name}"));
            self.text.push('\n');
        }
        self.body("    ", "Unknown", &[], &format!(" : {name}"));
        self.text.push_str("}\n");
    }

    fn body(&mut self, pad: &str, name: &str, fields: &[Field], parent: &str) {
        if fields.is_empty() {
            let _ = writeln!(self.text, "{pad}@Serializable\n{pad}data object {name}{parent}");
            return;
        }
        let _ = writeln!(self.text, "{pad}@Serializable\n{pad}data class {name}(");
        for field in fields {
            self.notes(&format!("{pad}    "), field.notes);
            let Field { name, kind, blank, .. } = field;
            let _ = writeln!(self.text, "{pad}    val {name}: {kind} = {blank},");
        }
        let _ = writeln!(self.text, "{pad}){parent}");
    }

    fn notes(&mut self, pad: &str, notes: &[&str]) {
        if !notes.is_empty() {
            let text: Vec<_> = notes.iter().map(|note| note.trim()).collect();
            let _ = writeln!(self.text, "{pad}/** {} */", text.join(" "));
        }
    }
}

#[test]
fn the_phone_speaks_the_same_language() {
    let mut book = Book { text: HEAD.into(), ..Book::default() };
    wire::News::describe(&mut book);
    wire::Order::describe(&mut book);
    wire::Done::describe(&mut book);
    wire::Knock::describe(&mut book);
    wire::Welcome::describe(&mut book);
    wire::Away::describe(&mut book);
    wire::Kept::describe(&mut book);
    wire::Heard::describe(&mut book);
    wire::Trouble::describe(&mut book);
    if FILE.replace('\r', "") != book.text {
        if let Some(dir) = std::env::var_os("PREVIEW_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("Wire.kt"), &book.text).unwrap();
        }
        panic!("android/…/data/Wire.kt отстал от src/phone/wire.rs. Вот свежий:\n{}", book.text);
    }
}
