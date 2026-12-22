//! Ровно столько HTTP, сколько нужно телефону.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    io::{Read, Write},
};

const HEAD: usize = 16 * 1024;

#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub key: String,
    pub body: Vec<u8>,
}

/// Читает запрос. `None` — телефон закрыл соединение между запросами.
pub fn read(
    stream: &mut impl Read,
    rest: &mut Vec<u8>,
    limit: impl Fn(&str) -> usize,
) -> Result<Option<Request>> {
    let mut piece = [0; 8192];
    let (mut request, size, start) = loop {
        if let Some(found) = head(rest)? {
            break found;
        }
        ensure!(rest.len() < HEAD, "Слишком длинный запрос");
        match stream.read(&mut piece) {
            Ok(0) if rest.is_empty() => return Ok(None),
            Ok(0) => bail!("Запрос оборвался"),
            Ok(n) => rest.extend_from_slice(&piece[..n]),
            Err(_) if rest.is_empty() => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    };
    ensure!(size <= limit(&request.path), "Слишком большой файл");
    rest.drain(..start);
    while rest.len() < size {
        let n = stream.read(&mut piece)?;
        ensure!(n > 0, "Запрос оборвался");
        rest.extend_from_slice(&piece[..n]);
    }
    request.body = rest.drain(..size).collect();
    Ok(Some(request))
}

fn head(bytes: &[u8]) -> Result<Option<(Request, usize, usize)>> {
    let mut headers = [httparse::EMPTY_HEADER; 48];
    let mut parsed = httparse::Request::new(&mut headers);
    let start = match parsed.parse(bytes)? {
        httparse::Status::Complete(start) => start,
        httparse::Status::Partial => return Ok(None),
    };
    let url = reqwest::Url::parse("http://pc")?.join(parsed.path.unwrap_or("/"))?;
    let mut request = Request {
        method: parsed.method.unwrap_or_default().to_owned(),
        path: url.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        ..Request::default()
    };
    let mut size = 0;
    for header in parsed.headers.iter() {
        let value = std::str::from_utf8(header.value).context("Непонятный заголовок")?;
        if header.name.eq_ignore_ascii_case("content-length") {
            size = value.trim().parse()?;
        } else if header.name.eq_ignore_ascii_case("authorization") {
            request.key = value.strip_prefix("Bearer ").unwrap_or_default().trim().to_owned();
        } else if header.name.eq_ignore_ascii_case("transfer-encoding") {
            bail!("Так запросы не принимаются");
        }
    }
    Ok(Some((request, size, start)))
}

pub fn write(stream: &mut impl Write, status: u16, kind: &str, body: &[u8]) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status} -\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    Ok(stream.flush()?)
}

/// Ответ, который продолжается, пока телефон слушает.
pub struct Stream<'a, W: Write>(&'a mut W);

impl<'a, W: Write> Stream<'a, W> {
    pub fn open(out: &'a mut W) -> Result<Self> {
        out.write_all(b"HTTP/1.1 200 -\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\n\r\n")?;
        Ok(Self(out))
    }

    pub fn line(&mut self, text: &str) -> Result<()> {
        write!(self.0, "{:x}\r\n{text}\n\r\n", text.len() + 1)?;
        Ok(self.0.flush()?)
    }

    pub fn close(self) -> Result<()> {
        self.0.write_all(b"0\r\n\r\n")?;
        Ok(self.0.flush()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(text: &[u8]) -> Result<Option<Request>> {
        read(&mut &*text, &mut Vec::new(), |_| 10)
    }

    #[test]
    fn requests_are_read_one_after_another() {
        let two = "POST /order?chat=a%20b HTTP/1.1\r\nAuthorization: Bearer key\r\nContent-Length: 4\r\n\r\nтыGET /live HTTP/1.1\r\n\r\n";
        let (mut stream, mut rest) = (two.as_bytes(), Vec::new());
        let first = read(&mut stream, &mut rest, |_| 10).unwrap().unwrap();
        assert_eq!((first.method.as_str(), first.path.as_str()), ("POST", "/order"));
        assert_eq!((first.key.as_str(), first.body.as_slice()), ("key", "ты".as_bytes()));
        assert_eq!(first.query["chat"], "a b");
        let second = read(&mut stream, &mut rest, |_| 10).unwrap().unwrap();
        assert_eq!((second.path.as_str(), second.body.len()), ("/live", 0));
        assert!(read(&mut stream, &mut rest, |_| 10).unwrap().is_none());
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(get(b"").unwrap().is_none());
        assert!(get(b"GET / HT").is_err());
        assert!(get(b"\x16\x03\x01\x02\x00").is_err());
        assert!(get(b"POST / HTTP/1.1\r\nContent-Length: 11\r\n\r\n12345678901").is_err());
        assert!(get(b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n123").is_err());
        assert!(get(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").is_err());
        assert!(get(&[b'a'; HEAD * 2]).is_err());
    }
}
