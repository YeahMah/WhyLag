//! Sends an export to the inbox of the developer. Only after the user saw what is in it and
//! agreed, each time. The other side is in `inbox/`.

use crate::{
    export, log,
    web::{self, Server},
};

/// Where the inbox is, without "https://". Without an address there is no button.
const HOST: &str = "whylag-inbox.whylag.workers.dev";
/// The inbox takes no more than this.
const LARGEST: usize = 1 << 20;

/// Older things are not sent. "Save the report" still has them.
const DAYS: u64 = 30;

const NO_ANSWER: &str = "Not sent. Check your internet and try again.";
const TOO_MANY: &str = "You already sent several today. Try again tomorrow.";
const FULL: &str = "Not sent. The inbox takes nothing right now, try again tomorrow.";
const REFUSED: &str = "Not sent. The inbox did not accept the report, save it instead.";

/// Everything that can go wrong here.
pub const FAILURES: [&str; 4] = [NO_ANSWER, TOO_MANY, FULL, REFUSED];

fn inbox() -> Option<Server<'static>> {
    // For tests with inbox/local.js. A finished program never has this.
    #[cfg(debug_assertions)]
    if let Some(port) = option_env!("WHYLAG_INBOX_PORT") {
        return Some(Server { host: "127.0.0.1", port: port.parse().ok() });
    }
    (!HOST.is_empty()).then_some(Server { host: HOST, port: None })
}

/// Whether there is an inbox to send to.
pub fn possible() -> bool {
    inbox().is_some()
}

/// What would be sent now.
pub fn text() -> String {
    export::text(log::now().saturating_sub(DAYS * 86400))
}

/// Returns the number of the file in the inbox, or what went wrong.
pub fn send(text: &str) -> Result<String, &'static str> {
    if text.len() > LARGEST {
        return Err(REFUSED);
    }
    let answer = inbox().and_then(|server| web::ask(server, "/send", Some(text), 1000));
    let (status, body) = answer.ok_or(NO_ANSWER)?;
    understand(status, &body)
}

fn understand(status: u32, body: &[u8]) -> Result<String, &'static str> {
    match status {
        // Something else than the inbox can answer too, such as the login page of a hotel.
        200 | 201 => std::str::from_utf8(body)
            .ok()
            .filter(|code| code.len() == 6 && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
            .map(String::from)
            .ok_or(NO_ANSWER),
        429 => Err(TOO_MANY),
        400 | 413 => Err(REFUSED),
        500.. => Err(FULL),
        _ => Err(NO_ANSWER),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_inbox() {
        assert_eq!(understand(201, b"A7K2M9"), Ok("A7K2M9".into()));
        assert_eq!(understand(200, b"<html>"), Err(NO_ANSWER));
        assert_eq!(understand(429, b""), Err(TOO_MANY));
        assert_eq!(understand(400, b""), Err(REFUSED));
        assert_eq!(understand(503, b""), Err(FULL));
        assert_eq!(understand(302, b""), Err(NO_ANSWER));
    }

    /// Needs inbox/local.js: set WHYLAG_INBOX_PORT=8787, then
    /// cargo test --lib send -- --ignored
    #[test]
    #[ignore]
    fn a_real_export_arrives() {
        let text = text();
        let code = send(&text).unwrap();
        assert_eq!(send(&text), Ok(code)); // the same again
        assert_eq!(send("something else"), Err(REFUSED));
    }
}
