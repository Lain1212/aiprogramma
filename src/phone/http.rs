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
    /// Сколько байт в теле. Само тело ещё не прочитано.
    pub size: u64,
    /// Телефон не пошлёт тело, пока не услышит [`go_on`].
    pub polite: bool,
}

/// Читает запрос без тела. `None` — телефон закрыл соединение между запросами.
pub fn read(stream: &mut impl Read, rest: &mut Vec<u8>) -> Result<Option<Request>> {
    let mut piece = [0; 8192];
    let (request, start) = loop {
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
    rest.drain(..start);
    Ok(Some(request))
}

pub fn go_on(stream: &mut impl Write) -> Result<()> {
    stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    Ok(stream.flush()?)
}

pub fn body(stream: &mut impl Read, rest: &mut Vec<u8>, size: u64, limit: u64) -> Result<Vec<u8>> {
    ensure!(size <= limit, "Слишком большой файл");
    let mut body = Vec::new();
    pour(stream, rest, size, &mut body)?;
    Ok(body)
}

/// Переливает тело запроса, не собирая его в памяти.
pub fn pour(
    stream: &mut impl Read,
    rest: &mut Vec<u8>,
    size: u64,
    out: &mut impl Write,
) -> Result<()> {
    let ready = rest.len().min(usize::try_from(size).unwrap_or(usize::MAX));
    out.write_all(&rest[..ready])?;
    rest.drain(..ready);
    let left = size - ready as u64;
    let came = std::io::copy(&mut stream.take(left), out)?;
    ensure!(came == left, "Запрос оборвался");
    Ok(())
}

fn head(bytes: &[u8]) -> Result<Option<(Request, usize)>> {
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
    for header in parsed.headers.iter() {
        let value = std::str::from_utf8(header.value).context("Непонятный заголовок")?;
        if header.name.eq_ignore_ascii_case("content-length") {
            request.size = value.trim().parse()?;
        } else if header.name.eq_ignore_ascii_case("authorization") {
            request.key = value.strip_prefix("Bearer ").unwrap_or_default().trim().to_owned();
        } else if header.name.eq_ignore_ascii_case("expect") {
            request.polite = value.trim().eq_ignore_ascii_case("100-continue");
        } else if header.name.eq_ignore_ascii_case("transfer-encoding") {
            bail!("Так запросы не принимаются");
        }
    }
    Ok(Some((request, start)))
}

pub fn write(stream: &mut impl Write, status: u16, kind: &str, body: &[u8]) -> Result<()> {
    send(stream, status, kind, body.len() as u64, &mut &*body)
}

pub fn send(
    stream: &mut impl Write,
    status: u16,
    kind: &str,
    size: u64,
    body: &mut impl Read,
) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} -\r\nContent-Type: {kind}\r\nContent-Length: {size}\r\nCache-Control: no-store\r\n\r\n"
    )?;
    let sent = std::io::copy(&mut body.take(size), stream)?;
    ensure!(sent == size, "Файл изменился во время отправки");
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

    fn get(mut text: &[u8]) -> Result<Option<(Request, Vec<u8>)>> {
        let mut rest = Vec::new();
        let Some(request) = read(&mut text, &mut rest)? else { return Ok(None) };
        let body = body(&mut text, &mut rest, request.size, 10)?;
        Ok(Some((request, body)))
    }

    #[test]
    fn requests_are_read_one_after_another() {
        let two = "POST /order?chat=a%20b HTTP/1.1\r\nAuthorization: Bearer key\r\nContent-Length: 4\r\n\r\nтыGET /live HTTP/1.1\r\n\r\n";
        let (mut stream, mut rest) = (two.as_bytes(), Vec::new());
        let first = read(&mut stream, &mut rest).unwrap().unwrap();
        let text = body(&mut stream, &mut rest, first.size, 10).unwrap();
        assert_eq!((first.method.as_str(), first.path.as_str()), ("POST", "/order"));
        assert_eq!((first.key.as_str(), text.as_slice()), ("key", "ты".as_bytes()));
        assert_eq!(first.query["chat"], "a b");
        let second = read(&mut stream, &mut rest).unwrap().unwrap();
        assert_eq!((second.path.as_str(), second.size), ("/live", 0));
        assert!(read(&mut stream, &mut rest).unwrap().is_none());
    }

    #[test]
    fn a_big_file_flows_past_the_memory() {
        let head = "POST /file HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 20000\r\n\r\n";
        let text = [head.as_bytes(), &[7; 20000], b"GET /live HTTP/1.1\r\n\r\n"].concat();
        let (mut stream, mut rest, mut file) = (text.as_slice(), Vec::new(), Vec::new());
        let request = read(&mut stream, &mut rest).unwrap().unwrap();
        assert!(request.polite && body(&mut &[][..], &mut Vec::new(), request.size, 10).is_err());
        pour(&mut stream, &mut rest, request.size, &mut file).unwrap();
        assert_eq!(file, [7; 20000]);
        assert_eq!(read(&mut stream, &mut rest).unwrap().unwrap().path, "/live");
        let mut answer = Vec::new();
        assert!(send(&mut answer, 200, "x", 5, &mut &b"123"[..]).is_err());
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
