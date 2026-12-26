use super::browser::{companion_url_allowed, title_is_private};
use super::BrowserFrameIn;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Inbox {
    session: Option<String>,
    pub latest: Option<BrowserFrameIn>,
    /// Counts accepted frames, so the capture loop can tell a new page from a
    /// frame that an earlier capture left unconsumed.
    pub seq: u64,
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
            // Any newly arriving frame invalidates the previously queued one,
            // including frames rejected below, so stale pages cannot linger.
            self.latest = None;
            if frame.session.as_ref() != Some(session) || frame.url.is_none() {
                return None;
            }
            // Companion frames are optional, but must still be ordinary
            // permitted pages with explicit normal-mode confirmation. Never
            // queue private/protected/unknown frames.
            if frame.private != Some(false)
                || frame.title.as_deref().is_some_and(title_is_private)
                || frame
                    .url
                    .as_deref()
                    .is_none_or(|u| companion_url_allowed(u).is_err())
            {
                return None;
            }
            self.latest = Some(frame);
            self.seq += 1;
        }
        Some(session.clone())
    }
}

pub fn spawn_inbox(inbox: Arc<Mutex<Inbox>>) -> Result<(), String> {
    let server = tiny_http::Server::http("127.0.0.1:17331").map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let mut body = String::new();
            let valid = req.method() == &tiny_http::Method::Post
                && req.body_length().is_some_and(|n| n <= 5_000_000)
                && req
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("X-Second-Memory") && h.value.as_str() == "native");
            let session = if valid && req.as_reader().read_to_string(&mut body).is_ok() {
                inbox.lock().unwrap().accept(&body)
            } else {
                None
            };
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
        let request = serde_json::json!({"session":inbox.accept("{}"),"url":"https://example.org","private":false}).to_string();
        assert!(inbox.accept(&request).is_some());
        inbox.reset(false);
        assert!(inbox.latest.is_none());
        assert!(inbox.accept(&request).is_none());
        inbox.reset(true);
        assert!(inbox.accept(&request).is_none());
    }

    #[test]
    fn sequence_changes_only_when_a_new_frame_is_accepted() {
        let mut inbox = Inbox::default();
        inbox.reset(true);
        let session = inbox.session.clone().unwrap();
        assert_eq!(inbox.seq, 0);
        let request = serde_json::json!({"session": session, "url": "https://example.org", "private": false}).to_string();
        inbox.accept(&request);
        assert_eq!(inbox.seq, 1);
        // A status ping is not a frame.
        inbox.accept("{}");
        assert_eq!(inbox.seq, 1);
        // The frame is still unconsumed, but the sequence does not change again,
        // so the capture loop does not treat it as new.
        assert!(inbox.latest.is_some());
        assert_eq!(inbox.seq, 1);
        inbox.accept(&request);
        assert_eq!(inbox.seq, 2);
    }

    #[test]
    fn rejects_private_protected_and_unknown_companion_frames() {
        let mut inbox = Inbox::default();
        inbox.reset(true);
        let session = inbox.session.clone().unwrap();
        for payload in [
            serde_json::json!({"session": session, "url": "chrome://settings", "private": false}),
            serde_json::json!({"session": session, "url": "file:///C:/secret.txt", "private": false}),
            serde_json::json!({"session": session, "url": "https://bank.test", "private": true}),
            // Missing/unknown privacy is rejected too.
            serde_json::json!({"session": session, "url": "https://bank.test"}),
            serde_json::json!({"session": session, "url": "https://bank.test", "title": "Bank - Incognito", "private": false}),
        ] {
            assert!(inbox.accept(&payload.to_string()).is_none());
        }
        assert!(inbox.latest.is_none());
        assert_eq!(inbox.seq, 0);
        let ok = serde_json::json!({"session": session, "url": "https://docs.example/page", "private": false});
        assert!(inbox.accept(&ok.to_string()).is_some());
        assert_eq!(inbox.seq, 1);
        // A rejected frame clears the queued frame so a stale page cannot be
        // consumed later.
        let private = serde_json::json!({"session": session, "url": "https://bank.test", "private": true});
        assert!(inbox.accept(&private.to_string()).is_none());
        assert!(inbox.latest.is_none());
        assert_eq!(inbox.seq, 1);
    }
}
