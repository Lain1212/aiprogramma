use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::io::{BufRead, Read};

pub const LIST_CHANGED: &str = "notifications/tools/list_changed";
const BRIEF: usize = 360;

pub fn me() -> Value {
    json!({"name":"local-pc-agent","version":env!("CARGO_PKG_VERSION")})
}

pub fn hello(protocol: &str) -> Value {
    json!({"protocolVersion":protocol,"capabilities":{},"clientInfo":me()})
}

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

pub fn notice(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":params})
}

pub fn refusal(message: &Value) -> Option<Value> {
    let (id, method) = (message.get("id")?, message["method"].as_str()?);
    Some(if method == "ping" {
        json!({"jsonrpc":"2.0","id":id,"result":{}})
    } else {
        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Not supported by this client"}})
    })
}

pub fn line(reader: &mut impl BufRead, limit: usize) -> Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let size = reader.take(limit as u64 + 1).read_until(b'\n', &mut line)?;
    ensure!(size <= limit, "Слишком большой ответ");
    ensure!(size == 0 || line.last() == Some(&b'\n'), "Ответ оборвался");
    Ok((size > 0).then_some(line))
}

pub fn brief(value: &Value) -> String {
    let text = value.as_str().unwrap_or("нет описания").chars();
    text.filter(|c| !c.is_control()).take(BRIEF).collect()
}

#[derive(Debug, PartialEq)]
pub enum Fault {
    Refused { code: i64, text: String, data: Value },
    Status(u16, String),
    Locked,
    Stopped,
    Late,
    Lost(String),
}

pub fn modern(code: i64) -> bool {
    (-32022..=-32020).contains(&code)
}

pub fn outcome(mut reply: Value) -> Result<Value, Fault> {
    if let Some(error) = reply.get("error") {
        return Err(Fault::Refused {
            code: error["code"].as_i64().unwrap_or_default(),
            text: brief(&error["message"]),
            data: error["data"].clone(),
        });
    }
    Ok(reply["result"].take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_may_only_check_that_we_are_here() {
        let ping = refusal(&json!({"jsonrpc":"2.0","id":"a","method":"ping"})).unwrap();
        assert_eq!(ping, json!({"jsonrpc":"2.0","id":"a","result":{}}));
        let roots = refusal(&json!({"jsonrpc":"2.0","id":7,"method":"roots/list"})).unwrap();
        assert_eq!((&roots["id"], &roots["error"]["code"]), (&json!(7), &json!(-32601)));
        assert!(refusal(&notice(LIST_CHANGED, json!({}))).is_none());
        assert!(refusal(&json!({"id":7,"result":{}})).is_none());
    }

    #[test]
    fn a_line_is_whole_or_it_is_an_error() {
        let mut stream = &b"{}\r\n[]\n"[..];
        assert_eq!(line(&mut stream, 4).unwrap().unwrap(), b"{}\r\n");
        assert_eq!(line(&mut stream, 4).unwrap().unwrap(), b"[]\n");
        assert!(line(&mut stream, 4).unwrap().is_none());
        assert!(line(&mut &b"{}\n"[..], 2).is_err() && line(&mut &b"{}"[..], 5).is_err());
    }
}
