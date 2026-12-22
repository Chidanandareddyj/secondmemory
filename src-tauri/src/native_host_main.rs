//! Chrome/Edge native messaging host: length-prefixed stdin JSON -> localhost inbox.

use std::io::{Read, Write};

fn main() {
    loop {
        let mut lenb = [0u8; 4];
        if std::io::stdin().read_exact(&mut lenb).is_err() {
            break;
        }
        let len = u32::from_le_bytes(lenb) as usize;
        if len == 0 || len > 5_000_000 {
            break;
        }
        let mut buf = vec![0u8; len];
        if std::io::stdin().read_exact(&mut buf).is_err() {
            break;
        }
        let reply = post(&buf).unwrap_or_else(|_| br#"{"error":"inbox unavailable"}"#.to_vec());
        let n = (reply.len() as u32).to_le_bytes();
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(&n);
        let _ = out.write_all(&reply);
        let _ = out.flush();
    }
}

fn post(body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut s = std::net::TcpStream::connect("127.0.0.1:17331")?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
    s.set_write_timeout(Some(std::time::Duration::from_secs(3)))?;
    let header = format!(
        "POST / HTTP/1.1\r\nX-Second-Memory: native\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(header.as_bytes())?;
    s.write_all(body)?;
    let mut response = String::new();
    s.take(4096).read_to_string(&mut response)?;
    let (_, json) = response.split_once("\r\n\r\n").ok_or(std::io::ErrorKind::InvalidData)?;
    let value: serde_json::Value = serde_json::from_str(json)?;
    Ok(value.to_string().into_bytes())
}
