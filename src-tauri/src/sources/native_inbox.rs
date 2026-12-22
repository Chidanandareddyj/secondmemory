use super::BrowserFrameIn;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Inbox {
    session: Option<String>,
    pub latest: Option<BrowserFrameIn>,
}

impl Inbox {
    pub fn reset(&mut self, enabled: bool) {
        self.latest = None;
        self.session = enabled.then(|| uuid::Uuid::new_v4().to_string());
    }

    fn accept(&mut self, body: &str) -> Option<String> {
        let session = self.session.as_ref()?;
        let frame: BrowserFrameIn = serde_json::from_str(body).ok()?;
        if frame.session.is_some() || frame.url.is_some() {
            if frame.session.as_ref() != Some(session) || frame.url.is_none() { return None; }
            self.latest = Some(frame);
        }
        Some(session.clone())
    }
}

pub fn spawn_inbox(inbox: Arc<Mutex<Inbox>>) -> Result<(), String> {
    let server = tiny_http::Server::http("127.0.0.1:17331").map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let mut body = String::new();
            let valid = req.method() == &tiny_http::Method::Post &&
                req.body_length().is_some_and(|n| n <= 5_000_000) &&
                req.headers().iter().any(|h| h.field.equiv("X-Second-Memory") && h.value.as_str()=="native");
            let session = if valid && req.as_reader().read_to_string(&mut body).is_ok() {
                inbox.lock().unwrap().accept(&body)
            } else { None };
            let reply = serde_json::json!({"session":session}).to_string();
            if req.respond(tiny_http::Response::from_string(reply)).is_err() {
                eprintln!("Browser host disconnected");
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_discards_queued_and_stale_frames() {
        let mut inbox = Inbox::default();
        assert!(inbox.accept("{}").is_none());
        inbox.reset(true);
        let request = serde_json::json!({"session":inbox.accept("{}"),"url":"https://example.org"}).to_string();
        assert!(inbox.accept(&request).is_some());
        inbox.reset(false);
        assert!(inbox.latest.is_none());
        assert!(inbox.accept(&request).is_none());
        inbox.reset(true);
        assert!(inbox.accept(&request).is_none());
    }
}
