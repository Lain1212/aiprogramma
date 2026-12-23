//! Схемы чужих инструментов. Из них собирается новая, короткая: лишнее стоит токенов,
//! а из-за одной непонятной части llama.cpp отклоняет весь запрос.
use crate::text::clip;
use serde_json::{Map, Value, json};
use std::cell::Cell;

const TYPES: [&str; 6] = ["string", "integer", "number", "boolean", "array", "object"];
const DEEP: usize = 6;
const MANY: usize = 30;
const LONG: usize = 2_500;
/// Схема, которая ссылается сама на себя, могла бы разрастись без конца.
const PARTS: usize = 400;
/// Сколько знаков остаётся от описания поля верхнего уровня и вложенного.
const ABOUT: [(usize, usize); 3] = [(140, 70), (70, 0), (0, 0)];

pub fn simplify(schema: &Value) -> Value {
    let mut short = Value::Null;
    for about in ABOUT {
        short = Reader { root: schema, about, left: Cell::new(PARTS) }.node(schema, 0);
        if short.to_string().len() <= LONG {
            break;
        }
    }
    let useful = short["type"] == "object" && short["properties"].is_object();
    if useful { short } else { json!({"type":"object","properties":{}}) }
}

pub fn tidy(text: &str, longest: usize) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    clip(&words.join(" "), longest)
}

struct Reader<'a> {
    root: &'a Value,
    about: (usize, usize),
    left: Cell<usize>,
}

impl Reader<'_> {
    fn node(&self, schema: &Value, depth: usize) -> Value {
        let left = self.left.get();
        self.left.set(left.saturating_sub(1));
        let mut out = match self.follow(schema) {
            Some(found) if depth <= DEEP && left > 0 => self.shape(found, depth),
            _ => Map::new(),
        };
        let longest = if depth <= 1 { self.about.0 } else { self.about.1 };
        if depth > 0
            && longest > 0
            && let Some(about) = schema["description"].as_str().or(schema["title"].as_str())
        {
            out.insert("description".into(), json!(tidy(about, longest)));
        }
        Value::Object(out)
    }

    fn follow<'b>(&'b self, mut schema: &'b Value) -> Option<&'b Value> {
        for _ in 0..DEEP {
            let Some(link) = schema["$ref"].as_str() else { return Some(schema) };
            schema = self.root.pointer(link.strip_prefix('#')?)?;
        }
        None
    }

    fn shape(&self, schema: &Value, depth: usize) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(values) = choice(schema) {
            out.insert("enum".into(), values);
            return out;
        }
        for name in ["anyOf", "oneOf"] {
            if let Some(ways) = schema[name].as_array().filter(|_| schema["properties"].is_null()) {
                return self.ways(ways, depth);
            }
        }
        let parts = schema["allOf"].as_array().map_or(&[][..], Vec::as_slice);
        let parts = parts.iter().filter_map(|part| self.follow(part));
        let all: Vec<_> = std::iter::once(schema).chain(parts).collect();
        let Some(kind) = all.iter().find_map(|part| kind(part)) else { return out };
        out.insert("type".into(), json!(kind));
        if kind == "array" && !schema["items"].is_null() {
            out.insert("items".into(), self.node(&schema["items"], depth + 1));
        }
        let fields: Map<_, _> = all
            .iter()
            .filter_map(|part| part["properties"].as_object())
            .flatten()
            .map(|(name, field)| (name.clone(), self.node(field, depth + 1)))
            .collect();
        if kind == "object" && !fields.is_empty() {
            let mut required: Vec<_> = all
                .iter()
                .filter_map(|part| part["required"].as_array())
                .flatten()
                .filter_map(Value::as_str)
                .filter(|name| fields.contains_key(*name))
                .collect();
            required.dedup();
            if !required.is_empty() {
                out.insert("required".into(), json!(required));
            }
            out.insert("properties".into(), Value::Object(fields));
        }
        out
    }

    /// Варианты: `null` значит «можно не указывать», его отбрасываем.
    fn ways(&self, ways: &[Value], depth: usize) -> Map<String, Value> {
        let useful = ways.iter().filter(|way| way["type"] != "null");
        let mut found: Vec<Value> = Vec::new();
        for way in useful.map(|way| self.node(way, depth + 1)) {
            if !found.contains(&way) {
                found.push(way);
            }
        }
        if let [Value::Object(only)] = found.as_slice() {
            return only.clone();
        }
        let values: Option<Vec<_>> = found.iter().map(|way| way["enum"].as_array()).collect();
        match values {
            Some(values) if !values.is_empty() => {
                Map::from_iter([("enum".into(), values.into_iter().flatten().cloned().collect())])
            }
            _ if (2..=4).contains(&found.len()) => Map::from_iter([("anyOf".into(), Value::Array(found))]),
            _ => Map::new(),
        }
    }
}

fn choice(schema: &Value) -> Option<Value> {
    if let Some(only) = schema.get("const").filter(|value| !value.is_object() && !value.is_array()) {
        return Some(json!([only]));
    }
    let simple = |value: &&Value| value.is_string() || value.is_number() || value.is_boolean();
    let values: Vec<_> = schema["enum"].as_array()?.iter().filter(simple).collect();
    (1..=MANY).contains(&values.len()).then(|| json!(values))
}

fn kind(schema: &Value) -> Option<&str> {
    let known = |name: &&str| TYPES.contains(name);
    match &schema["type"] {
        Value::String(name) => Some(name.as_str()).filter(known),
        Value::Array(names) => {
            let mut names = names.iter().filter_map(Value::as_str).filter(|name| *name != "null");
            let first = names.next().filter(known);
            first.filter(|_| names.next().is_none())
        }
        _ if schema["properties"].is_object() => Some("object"),
        _ if schema["items"].is_object() => Some("array"),
        _ => None,
    }
}

/// Маленькая модель пишет числа и списки строкой, а необязательное поле — как null.
pub fn fit(args: Value, schema: &Value) -> Value {
    let Value::Object(args) = args else { return json!({}) };
    let needed = |name: &str| schema["required"].as_array().is_some_and(|all| all.iter().any(|x| x == name));
    let fitted = args.into_iter().filter(|(name, value)| !value.is_null() || needed(name)).map(|(name, value)| {
        let wanted = kind(&schema["properties"][&name]);
        let read = value.as_str().and_then(|text| serde_json::from_str::<Value>(text.trim()).ok());
        let better = read.filter(|read| match wanted {
            Some("integer") => read.is_i64() || read.is_u64(),
            Some("number") => read.is_number(),
            Some("boolean") => read.is_boolean(),
            Some("array") => read.is_array(),
            Some("object") => read.is_object(),
            _ => false,
        });
        (name, better.unwrap_or(value))
    });
    Value::Object(fitted.collect())
}

/// Поля одной строкой: так модель читает найденный инструмент. Звёздочка значит «обязательно».
pub fn signature(schema: &Value) -> String {
    let Some(fields) = schema["properties"].as_object().filter(|fields| !fields.is_empty()) else {
        return "  без параметров".into();
    };
    let required = schema["required"].as_array();
    let needed = |name: &String| required.is_some_and(|all| all.iter().any(|x| x == name));
    let mut fields: Vec<_> = fields.iter().collect();
    fields.sort_by_key(|(name, _)| !needed(name));
    let line = |(name, field): (&String, &Value)| {
        let star = if needed(name) { "*" } else { "" };
        let about = field["description"].as_str().map(|text| format!(" — {text}")).unwrap_or_default();
        format!("  {name}{star}: {}{about}", shape(field))
    };
    fields.into_iter().map(line).collect::<Vec<_>>().join("\n")
}

fn shape(field: &Value) -> String {
    if let Some(values) = field["enum"].as_array() {
        let bare = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        return values.iter().map(bare).collect::<Vec<_>>().join(" | ");
    }
    if let Some(ways) = field["anyOf"].as_array() {
        return ways.iter().map(shape).collect::<Vec<_>>().join(" или ");
    }
    match field["type"].as_str() {
        Some("array") if field["items"].is_object() => format!("[{}]", shape(&field["items"])),
        Some("object") if field["properties"].is_object() => {
            let fields = field["properties"].as_object().into_iter().flatten();
            let inner: Vec<_> = fields.map(|(name, field)| format!("{name}: {}", shape(field))).collect();
            format!("{{{}}}", inner.join(", "))
        }
        Some(kind) => kind.into(),
        None => "что угодно".into(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Всё, от чего llama.cpp отказывается целиком.
    pub fn nasty() -> Vec<Value> {
        vec![
            Value::Null,
            json!(true),
            json!({"type":"object"}),
            json!({"type":["object","null"],"properties":{"a":{"type":[]},"b":{"type":"date"},"c":false,"d":true,"e":7}}),
            json!({"type":"object","properties":{"a":{"$ref":"https://example.com/x"},"b":{"$ref":"#/$defs/no"},"c":{"$ref":"#/$defs/tree"}},
                "$defs":{"tree":{"type":"object","properties":{"kids":{"type":"array","items":{"$ref":"#/$defs/tree"}}}}}}),
            json!({"type":"object","required":["a","zzz"],"properties":{
                "a":{"type":"string","pattern":"(?<=x)[\\p{L}]++$","format":"uri","minLength":-1},
                "b":{"type":"integer","minimum":"0","maximum":9e99},
                "c":{"enum":[]},"d":{"enum":[{"x":1},null]},"e":{"anyOf":[]},"f":{"oneOf":"x"}}}),
            json!({"allOf":[{"type":"object","properties":{"a":{"type":"string"}},"required":["a"]},
                {"properties":{"b":{"not":{"type":"string"}},"c":{"type":"array","items":[{"type":"string"}]}}}]}),
            json!({"type":"object","properties":{"точка [x]":{"type":"string","description":"а\"б\n"},"$f":{"const":"<|im_end|>"}},
                "additionalProperties":{"type":"nothing"},"patternProperties":5,"if":true}),
        ]
    }

    #[test]
    fn only_simple_parts_are_left() {
        let schema = json!({"$schema":"x","type":"object","additionalProperties":false,"required":["action","gone"],
            "properties":{
                "action":{"type":"string","enum":["create","delete"],"description":"Что\n  сделать"},
                "size":{"anyOf":[{"type":"array","items":{"type":"number"}},{"type":"string"},{"type":"null"}],"default":null},
                "name":{"anyOf":[{"type":"string","minLength":1},{"type":"null"}],"title":"Имя"},
                "mode":{"oneOf":[{"const":"a"},{"const":"b"}]},
                "count":{"type":["integer","null"],"minimum":0,"maximum":10}}});
        assert_eq!(simplify(&schema), json!({"type":"object","required":["action"],"properties":{
            "action":{"enum":["create","delete"],"description":"Что сделать"},
            "size":{"anyOf":[{"type":"array","items":{"type":"number"}},{"type":"string"}]},
            "name":{"type":"string","description":"Имя"},
            "mode":{"enum":["a","b"]},
            "count":{"type":"integer"}}}));
    }

    #[test]
    fn nothing_dangerous_gets_through() {
        fn check(node: &Value, whole: &Value) {
            let map = node.as_object().unwrap_or_else(|| panic!("{whole}"));
            for (key, value) in map {
                match key.as_str() {
                    "type" => assert!(TYPES.contains(&value.as_str().unwrap()), "{whole}"),
                    "description" => assert!(value.is_string()),
                    "enum" => assert!(!value.as_array().unwrap().is_empty()),
                    "required" => assert!(value.as_array().unwrap().iter().all(|x| x.is_string())),
                    "items" => check(value, whole),
                    "anyOf" => value.as_array().unwrap().iter().for_each(|way| check(way, whole)),
                    "properties" => value.as_object().unwrap().values().for_each(|field| check(field, whole)),
                    other => panic!("{other}: {whole}"),
                }
            }
        }
        for schema in nasty() {
            let short = simplify(&schema);
            assert_eq!(short["type"], "object", "{schema}");
            check(&short, &short);
        }
        let tree = &simplify(&nasty()[4])["properties"];
        assert_eq!((&tree["a"], &tree["b"], &tree["c"]["type"]), (&json!({}), &json!({}), &json!("object")));
        assert_eq!(simplify(&nasty()[6])["required"], json!(["a"]));
    }

    #[test]
    fn a_huge_schema_loses_descriptions_first() {
        let fields: Map<_, _> = (0..30)
            .map(|i| (format!("field{i}"), json!({"type":"string","description":"слово ".repeat(40)})))
            .collect();
        let short = simplify(&json!({"type":"object","properties":fields}));
        assert!(short.to_string().len() <= LONG && short["properties"].as_object().unwrap().len() == 30);
    }

    #[test]
    fn small_mistakes_of_the_model_are_mended() {
        let schema = json!({"type":"object","required":["name"],"properties":{"count":{"type":"integer"},
            "tags":{"type":"array"},"on":{"type":"boolean"},"name":{"type":"string"},"note":{"type":"string"}}});
        let args = json!({"count":"5","tags":"[\"a\"]","on":"true","name":"7","note":null});
        assert_eq!(fit(args, &schema), json!({"count":5,"tags":["a"],"on":true,"name":"7"}));
        assert_eq!(fit(json!({"name":null,"count":"пять"}), &schema), json!({"name":null,"count":"пять"}));
        assert_eq!(fit(json!("x"), &schema), json!({}));
    }

    #[test]
    fn parameters_fit_in_short_lines() {
        let schema = json!({"type":"object","required":["name"],"properties":{
            "at":{"type":"array","items":{"type":"number"},"description":"Место"},
            "how":{"anyOf":[{"enum":["a","b"]},{"type":"object","properties":{"x":{"type":"integer"}}}]},
            "name":{"type":"string"}}});
        assert_eq!(signature(&schema), "  name*: string\n  at: [number] — Место\n  how: a | b или {x: integer}");
        assert_eq!(signature(&json!({"type":"object"})), "  без параметров");
    }
}
