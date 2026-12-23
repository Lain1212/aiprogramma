//! Дерево команды, каким его увидел сам PowerShell.
use base64::{Engine, engine::general_purpose::STANDARD};

const DEEP: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Append,
    Array,
    Bin,
    Call,
    Cast,
    Cmd,
    Code,
    Each,
    Error,
    Expr,
    Flow,
    Func,
    Given,
    Group,
    Hash,
    If,
    Index,
    List,
    Loop,
    Member,
    Merge,
    Num,
    Param,
    Paren,
    Pipe,
    Set,
    Splat,
    StaticCall,
    StaticMember,
    Str,
    Sub,
    Switch,
    Text,
    Try,
    Type,
    Un,
    Unknown,
    Var,
    Write,
}

const KINDS: [(&str, Kind); 39] = [
    ("Append", Kind::Append),
    ("Array", Kind::Array),
    ("Bin", Kind::Bin),
    ("Call", Kind::Call),
    ("Cast", Kind::Cast),
    ("Cmd", Kind::Cmd),
    ("Code", Kind::Code),
    ("Each", Kind::Each),
    ("Error", Kind::Error),
    ("Expr", Kind::Expr),
    ("Flow", Kind::Flow),
    ("Func", Kind::Func),
    ("Given", Kind::Given),
    ("Group", Kind::Group),
    ("Hash", Kind::Hash),
    ("If", Kind::If),
    ("Index", Kind::Index),
    ("List", Kind::List),
    ("Loop", Kind::Loop),
    ("Member", Kind::Member),
    ("Merge", Kind::Merge),
    ("Num", Kind::Num),
    ("Param", Kind::Param),
    ("Paren", Kind::Paren),
    ("Pipe", Kind::Pipe),
    ("Set", Kind::Set),
    ("Splat", Kind::Splat),
    ("StaticCall", Kind::StaticCall),
    ("StaticMember", Kind::StaticMember),
    ("Str", Kind::Str),
    ("Sub", Kind::Sub),
    ("Switch", Kind::Switch),
    ("Text", Kind::Text),
    ("Try", Kind::Try),
    ("Type", Kind::Type),
    ("Un", Kind::Un),
    ("Unknown", Kind::Unknown),
    ("Var", Kind::Var),
    ("Write", Kind::Write),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub text: String,
    pub kids: Vec<Node>,
}

impl Node {
    /// Из ответа разборщика. `None` — ответ не похож на дерево.
    pub fn read(line: &str) -> Option<Self> {
        let mut words = line.split_ascii_whitespace();
        let node = Self::next(&mut words, 0)?;
        words.next().is_none().then_some(node)
    }

    fn next<'a>(words: &mut impl Iterator<Item = &'a str>, deep: usize) -> Option<Self> {
        let mut parts = words.next().filter(|_| deep < DEEP)?.split(':');
        let (name, count, text) = (parts.next()?, parts.next()?, parts.next()?);
        let kind = KINDS.iter().find(|(known, _)| *known == name)?.1;
        let text = String::from_utf8(STANDARD.decode(text).ok()?).ok()?;
        let count: usize = count.parse().ok()?;
        let kids = (0..count).map(|_| Self::next(words, deep + 1)).collect::<Option<_>>()?;
        Some(Self { kind, text, kids })
    }

    pub fn is(&self, kind: Kind) -> bool {
        self.kind == kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_read_or_refused_whole() {
        let node = Node::read("Pipe:1: Cmd:2:QQ== Str:0:0LA= Num:0:NQ== ").unwrap();
        assert!(node.is(Kind::Pipe) && node.kids[0].text == "A");
        assert_eq!((node.kids[0].kids[0].text.as_str(), node.kids[0].kids[1].text.as_str()), ("а", "5"));
        for bad in ["", "Pipe:2: Num:0:NQ==", "Num:0:NQ== Num:0:NQ==", "Ой:0:", "Num:0:%%", "Num:x:", "Num"] {
            assert_eq!(Node::read(bad), None, "{bad}");
        }
        let deep = "Paren:1: ".repeat(DEEP + 5) + "Num:0:";
        assert_eq!(Node::read(&deep), None);
    }
}
