//! Minimal HTTP/1.1 for LocalSend: one exchange per connection (`Connection: close`).

use std::io::{self, BufRead, Read, Write};

const MOST_HEAD: usize = 32 * 1024;

/// For a response, `method` is "HTTP/1.1" and `target` the status code.
#[derive(Debug, Default)]
pub struct Head {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn length(&self) -> Option<u64> {
        self.header("content-length").and_then(|v| v.trim().parse().ok())
    }

    pub fn chunked(&self) -> bool {
        self.header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    }

    /// 0 if unparsable.
    pub fn status(&self) -> u16 {
        self.target.parse().unwrap_or(0)
    }
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

fn line(r: &mut impl BufRead, left: &mut usize) -> io::Result<String> {
    let mut buf = Vec::new();
    let n = r.by_ref().take(*left as u64 + 1).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
    }
    if n > *left || !buf.ends_with(b"\n") {
        return Err(bad("head too long"));
    }
    *left -= n;
    while buf.last().is_some_and(|c| *c == b'\n' || *c == b'\r') {
        buf.pop();
    }
    String::from_utf8(buf).map_err(|_| bad("head isn't text"))
}

pub fn read_head(r: &mut impl BufRead) -> io::Result<Head> {
    let mut left = MOST_HEAD;
    let first = line(r, &mut left)?;
    let mut words = first.splitn(3, ' ');
    let (method, target) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("").to_string());
    if method.is_empty() || target.is_empty() {
        return Err(bad("not HTTP"));
    }
    let mut headers = Vec::new();
    loop {
        let l = line(r, &mut left)?;
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
        if headers.len() > 100 {
            return Err(bad("too many headers"));
        }
    }
    Ok(Head { method, target, headers })
}

pub enum Body<R> {
    Length(R, u64),
    /// Bytes left in the current chunk, and whether the last chunk was read.
    Chunked(R, u64, bool),
    ToEnd(R),
}

impl<R: BufRead> Body<R> {
    pub fn of_request(head: &Head, r: R) -> Body<R> {
        if head.chunked() { Body::Chunked(r, 0, false) } else { Body::Length(r, head.length().unwrap_or(0)) }
    }

    pub fn of_answer(head: &Head, r: R) -> Body<R> {
        match (head.chunked(), head.length()) {
            (true, _) => Body::Chunked(r, 0, false),
            (false, Some(n)) => Body::Length(r, n),
            (false, None) if head.status() == 204 || head.status() == 304 => Body::Length(r, 0),
            (false, None) => Body::ToEnd(r),
        }
    }

    /// For JSON messages, not files.
    pub fn all(&mut self, most: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.take(most as u64 + 1).read_to_end(&mut out)?;
        if out.len() > most {
            return Err(bad("body too long"));
        }
        Ok(out)
    }
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Body::Length(r, left) => {
                if *left == 0 || buf.is_empty() {
                    return Ok(0);
                }
                let want = buf.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                let n = r.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "body cut short"));
                }
                *left -= n as u64;
                Ok(n)
            }
            Body::Chunked(r, left, done) => {
                if *done || buf.is_empty() {
                    return Ok(0);
                }
                if *left == 0 {
                    let mut most = 1024;
                    let size_line = line(r, &mut most)?;
                    let size = u64::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad("bad chunk"))?;
                    if size == 0 {
                        let mut most = MOST_HEAD;
                        while !line(r, &mut most)?.is_empty() {}
                        *done = true;
                        return Ok(0);
                    }
                    *left = size;
                }
                let want = buf.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                let n = r.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "chunk cut short"));
                }
                *left -= n as u64;
                if *left == 0 {
                    let mut most = 2;
                    line(r, &mut most)?;
                }
                Ok(n)
            }
            Body::ToEnd(r) => r.read(buf),
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "",
    }
}

pub fn answer(w: &mut impl Write, status: u16, json: Option<&[u8]>) -> io::Result<()> {
    let body = json.unwrap_or(b"");
    let kind = if json.is_some() { "Content-Type: application/json\r\n" } else { "" };
    write!(w, "HTTP/1.1 {status} {}\r\n{kind}Content-Length: {}\r\nConnection: close\r\n\r\n", reason(status), body.len())?;
    w.write_all(body)?;
    w.flush()
}

/// The caller writes the body after.
pub fn request(w: &mut impl Write, method: &str, host: &str, target: &str, kind: &str, length: u64) -> io::Result<()> {
    write!(w, "{method} {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: namiOS\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    #[test]
    fn a_request_with_its_body() {
        let said = b"POST /api/localsend/v2/register HTTP/1.1\r\nHost: x\r\ncontent-length: 5\r\n\r\nhello and more";
        let mut r = BufReader::new(&said[..]);
        let head = read_head(&mut r).unwrap();
        assert_eq!((head.method.as_str(), head.target.as_str()), ("POST", "/api/localsend/v2/register"));
        assert_eq!(head.header("Content-Length"), Some("5"));
        assert_eq!(Body::of_request(&head, &mut r).all(100).unwrap(), b"hello");
    }

    #[test]
    fn a_chunked_body() {
        let said = b"POST /u HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6;x=y\r\n world\r\n0\r\nTrailer: a\r\n\r\n";
        let mut r = BufReader::new(&said[..]);
        let head = read_head(&mut r).unwrap();
        let mut out = String::new();
        Body::of_request(&head, &mut r).read_to_string(&mut out).unwrap();
        assert_eq!(out, "hello world");
    }

    #[test]
    fn an_answer_and_its_end() {
        let mut w = Vec::new();
        answer(&mut w, 200, Some(br#"{"a":1}"#)).unwrap();
        let mut r = BufReader::new(Cursor::new(w));
        let head = read_head(&mut r).unwrap();
        assert_eq!(head.status(), 200);
        assert_eq!(Body::of_answer(&head, &mut r).all(100).unwrap(), br#"{"a":1}"#);
        let mut r = BufReader::new(&b"HTTP/1.1 204 No Content\r\n\r\n"[..]);
        let head = read_head(&mut r).unwrap();
        assert_eq!(Body::of_answer(&head, &mut r).all(10).unwrap(), b"");
    }

    #[test]
    fn whats_too_much_or_too_short() {
        let mut long = b"GET / HTTP/1.1\r\nX: ".to_vec();
        long.extend(vec![b'a'; MOST_HEAD]);
        long.extend(b"\r\n\r\n");
        assert!(read_head(&mut BufReader::new(&long[..])).is_err());
        assert!(read_head(&mut BufReader::new(&b""[..])).is_err());
        let said = b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort";
        let mut r = BufReader::new(&said[..]);
        let head = read_head(&mut r).unwrap();
        assert!(Body::of_request(&head, &mut r).all(100).is_err());
        let said = b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\n0123456789";
        let mut r = BufReader::new(&said[..]);
        let head = read_head(&mut r).unwrap();
        assert!(Body::of_request(&head, &mut r).all(5).is_err());
    }
}
