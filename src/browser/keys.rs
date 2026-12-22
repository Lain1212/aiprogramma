use anyhow::{Result, bail};
use serde_json::{Value, json};

const NAMED: [(&[&str], &str, &str, u32); 15] = [
    (&["enter", "return"], "Enter", "Enter", 13),
    (&["space", "пробел"], " ", "Space", 32),
    (&["escape", "esc"], "Escape", "Escape", 27),
    (&["tab"], "Tab", "Tab", 9),
    (&["up", "arrowup"], "ArrowUp", "ArrowUp", 38),
    (&["down", "arrowdown"], "ArrowDown", "ArrowDown", 40),
    (&["left", "arrowleft"], "ArrowLeft", "ArrowLeft", 37),
    (&["right", "arrowright"], "ArrowRight", "ArrowRight", 39),
    (&["pageup"], "PageUp", "PageUp", 33),
    (&["pagedown"], "PageDown", "PageDown", 34),
    (&["home"], "Home", "Home", 36),
    (&["end"], "End", "End", 35),
    (&["backspace"], "Backspace", "Backspace", 8),
    (&["delete", "del"], "Delete", "Delete", 46),
    (&["f5"], "F5", "F5", 116),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub name: String,
    key: String,
    code: String,
    number: u32,
    held: u32,
}

impl Press {
    pub fn parse(text: &str) -> Result<Self> {
        let name = text.trim().to_lowercase().replace(' ', "");
        let mut held = 0;
        let mut rest = name.as_str();
        while let Some((first, tail)) = rest.split_once('+').filter(|(_, tail)| !tail.is_empty()) {
            held |= match first {
                "alt" => 1,
                "ctrl" | "control" => 2,
                "shift" => 8,
                _ => bail!("Непонятное сочетание «{text}»"),
            };
            rest = tail;
        }
        if let Some((_, key, code, number)) =
            NAMED.iter().find(|(names, ..)| names.contains(&rest))
        {
            let (key, code) = ((*key).to_owned(), (*code).to_owned());
            return Ok(Self { name, key, code, number: *number, held });
        }
        let mut letters = rest.chars();
        match (letters.next(), letters.next()) {
            (Some(c), None) if c.is_ascii_alphanumeric() => {
                let upper = c.to_ascii_uppercase();
                let code = if c.is_ascii_digit() { format!("Digit{c}") } else { format!("Key{upper}") };
                Ok(Self { key: c.into(), code, number: upper.into(), held, name })
            }
            _ => bail!("Непонятная клавиша «{text}». Можно enter, escape, tab, space, стрелки, pagedown"),
        }
    }

    pub fn enter(&self) -> bool {
        self.key == "Enter"
    }

    pub fn escape(&self) -> bool {
        self.key == "Escape"
    }

    pub fn presses(&self) -> bool {
        matches!(self.key.as_str(), "Enter" | " ")
    }

    pub fn only_moves(&self) -> bool {
        !self.presses()
            && self.held & 3 == 0
            && self.key.len() > 1
            && !matches!(self.key.as_str(), "Backspace" | "Delete")
    }

    pub fn events(&self) -> [Value; 2] {
        let event = |kind: &str| {
            json!({"type":kind,"key":self.key,"code":self.code,"modifiers":self.held,
                "windowsVirtualKeyCode":self.number,"nativeVirtualKeyCode":self.number})
        };
        let text = match self.key.as_str() {
            "Enter" => "\r",
            key if key.len() == 1 => key,
            _ => "",
        };
        let mut down = event(if text.is_empty() || self.held & 3 > 0 { "rawKeyDown" } else { "keyDown" });
        if down["type"] == "keyDown" {
            down["text"] = json!(text);
        }
        [down, event("keyUp")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_understood_and_told_apart() {
        let key = |text: &str| Press::parse(text).unwrap();
        let [down, up] = key("Enter").events();
        assert_eq!((&down["type"], &down["text"]), (&json!("keyDown"), &json!("\r")));
        assert_eq!((&up["type"], &up["text"]), (&json!("keyUp"), &Value::Null));
        let [down, _] = key("Ctrl + A").events();
        assert_eq!((&down["type"], &down["modifiers"]), (&json!("rawKeyDown"), &json!(2)));
        assert_eq!((&down["code"], &down["windowsVirtualKeyCode"]), (&json!("KeyA"), &json!(65)));
        for quiet in ["esc", "PageDown", "tab", "shift+tab", "down"] {
            assert!(key(quiet).only_moves(), "{quiet}");
        }
        for loud in ["enter", "space", "ctrl+enter", "delete", "s", "ctrl+s", "alt+left"] {
            assert!(!key(loud).only_moves(), "{loud}");
        }
        assert!(key("ctrl+enter").enter() && key("esc").escape() && !key("a").presses());
        for bad in ["", "+", "win+r", "купить", "ctrl+"] {
            assert!(Press::parse(bad).is_err(), "{bad:?}");
        }
    }
}
