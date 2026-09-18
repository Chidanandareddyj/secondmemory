use crate::sources::{observation_from_browser, BrowserFrameIn};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

pub type BrowserFrame = BrowserFrameIn;

pub fn spawn_inbox(latest: Arc<Mutex<Option<BrowserFrameIn>>>) {
    std::thread::spawn(move || {
        let server = match tiny_http::Server::http("127.0.0.1:17331") {
            Ok(s) => s,
            Err(_) => return,
        };
        for mut req in server.incoming_requests() {
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            if let Ok(frame) = serde_json::from_str::<BrowserFrameIn>(&body) {
                *latest.lock().unwrap() = Some(frame);
            }
            let resp = tiny_http::Response::from_string("ok");
            let _ = req.respond(resp);
        }
    });
}

pub fn push_frame_for_test(stream_body: &str) -> std::io::Result<()> {
    let mut s = TcpStream::connect("127.0.0.1:17331")?;
    let req = format!(
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{}",
        stream_body.len(),
        stream_body
    );
    s.write_all(req.as_bytes())
}

pub fn observation_if_any(
    latest: &Arc<Mutex<Option<BrowserFrameIn>>>,
    denylist: &[String],
) -> Option<crate::domain::Observation> {
    let frame = latest.lock().unwrap().take()?;
    observation_from_browser(frame, denylist)
}
