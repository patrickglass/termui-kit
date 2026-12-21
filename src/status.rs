//! Program status reports: what a program is doing (idle, working, waiting on
//! the user, finished, failed), written to the terminal it runs in with the
//! [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status)
//! (OSC 7501, revision 0.4). A terminal that understands the report can show
//! it on the tab or window; one that does not ignores it.
//!
//! A [`ProgramStatus`] is one record. [`ProgramStatus::encode`] writes it as
//! `ESC ] 7501 ; state=…:app=…:msg=<base64> ESC \`, cleaning its free text and
//! keeping to the protocol's limits: a report that would break them is refused,
//! never written. The runtime writes a model's records when they change (see
//! [`Model::statuses`](crate::runtime::Model::statuses)).

use std::fmt;

/// The longest `msg` or `title`, in characters, after cleaning.
const MAX_TEXT_CHARS: usize = 200;
/// The longest decoded `msg`, in bytes.
const MAX_MSG_BYTES: usize = 2048;
/// The longest decoded `title`, in bytes.
const MAX_TITLE_BYTES: usize = 192;
/// The longest whole report, from `ESC ]` through `ESC \`.
const MAX_REPORT_BYTES: usize = 4096;
/// The longest `id`, in bytes.
const MAX_ID_BYTES: usize = 128;
/// The deepest `id`, in segments.
const MAX_ID_LEVELS: usize = 8;
/// The longest `id` segment or `app`, in bytes.
const MAX_NAME_BYTES: usize = 32;

/// What a program is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Waiting for the user to start something.
    Idle,
    /// Busy.
    Working,
    /// Finished something the user has not seen yet.
    Done,
    /// Waiting on the user, for the reason in `kind` when there is one.
    Blocked(Option<BlockedOn>),
    /// Failed.
    Error,
    /// Remove the record (and the records beneath it); with no id, every
    /// record on the terminal.
    Clear,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Done => "done",
            Self::Blocked(_) => "blocked",
            Self::Error => "error",
            Self::Clear => "clear",
        }
    }
}

/// Why a program is blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedOn {
    /// Approval to do something.
    Permission,
    /// An answer to a question.
    Question,
    /// A sign-in.
    Auth,
}

impl BlockedOn {
    fn name(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
            Self::Auth => "auth",
        }
    }
}

/// One status record. Each report replaces the record whole, so every report
/// carries all of it, including `app`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramStatus {
    state: State,
    id: Option<String>,
    progress: Option<u8>,
    app: Option<String>,
    title: Option<String>,
    msg: Option<String>,
}

/// Why a status cannot be reported.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StatusError {
    /// The id is not `segment("/"segment)*` with segments of 1 to 32 of
    /// `[A-Za-z0-9_.+-]`, at most 8 deep and 128 bytes. A terminal would
    /// ignore the report, and guessing another id would address the wrong
    /// record.
    InvalidId(String),
    /// The app is not 1 to 32 of `[A-Za-z0-9_.+-]`.
    InvalidApp(String),
    /// The report would be longer than the protocol allows.
    TooLong(usize),
}

impl fmt::Display for StatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId(id) => write!(f, "invalid program status id {id:?}"),
            Self::InvalidApp(app) => write!(f, "invalid program status app {app:?}"),
            Self::TooLong(bytes) => write!(
                f,
                "a program status report of {bytes} bytes is over {MAX_REPORT_BYTES}"
            ),
        }
    }
}

impl std::error::Error for StatusError {}

impl ProgramStatus {
    /// The root record in `state`, with nothing else.
    pub fn new(state: State) -> Self {
        Self {
            state,
            id: None,
            progress: None,
            app: None,
            title: None,
            msg: None,
        }
    }

    /// Address the record at `id` (`agent/build`) instead of the root.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The stable program identifier terminals group and filter by.
    #[must_use]
    pub fn with_app(mut self, app: impl Into<String>) -> Self {
        self.app = Some(app.into());
        self
    }

    /// Percent done, capped at 100. Reported only while working or blocked;
    /// without it progress is indeterminate.
    #[must_use]
    pub fn with_progress(mut self, percent: u8) -> Self {
        self.progress = Some(percent.min(100));
        self
    }

    /// A short label.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// One line saying what is going on.
    #[must_use]
    pub fn with_msg(mut self, msg: impl Into<String>) -> Self {
        self.msg = Some(msg.into());
        self
    }

    /// The state being reported.
    pub fn state(&self) -> State {
        self.state
    }

    /// The record's id, when one was set.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// How far along the work is, in percent.
    pub fn progress(&self) -> Option<u8> {
        self.progress
    }

    /// The program's name, when one was set.
    pub fn app(&self) -> Option<&str> {
        self.app.as_deref()
    }

    /// The title as given, before cleaning.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The message as given, before cleaning.
    pub fn msg(&self) -> Option<&str> {
        self.msg.as_deref()
    }

    /// The report's `key=value` pairs, joined by `:`: state, id, kind,
    /// progress, app, title, msg. `kind` is written only when blocked and
    /// `progress` only when working or blocked. Text is cleaned (see
    /// `clean_text`) and left out when nothing is left; `clear` carries only
    /// its id and app.
    pub fn pairs(&self) -> Result<String, StatusError> {
        let mut pairs = vec![format!("state={}", self.state.name())];
        if let Some(id) = &self.id {
            if !valid_id(id) {
                return Err(StatusError::InvalidId(id.clone()));
            }
            pairs.push(format!("id={id}"));
        }
        if let State::Blocked(Some(kind)) = self.state {
            pairs.push(format!("kind={}", kind.name()));
        }
        if let (State::Working | State::Blocked(_), Some(progress)) = (self.state, self.progress) {
            pairs.push(format!("progress={progress}"));
        }
        if let Some(app) = &self.app {
            if !valid_name(app) {
                return Err(StatusError::InvalidApp(app.clone()));
            }
            pairs.push(format!("app={app}"));
        }
        if self.state != State::Clear {
            let texts = [
                ("title", &self.title, MAX_TITLE_BYTES),
                ("msg", &self.msg, MAX_MSG_BYTES),
            ];
            for (key, text, max_bytes) in texts {
                let Some(text) = text else { continue };
                let text = clean_text(text, MAX_TEXT_CHARS, max_bytes);
                if !text.is_empty() {
                    pairs.push(format!("{key}={}", base64(text.as_bytes())));
                }
            }
        }
        Ok(pairs.join(":"))
    }

    /// The whole report: `ESC ] 7501 ; pairs ESC \`. Refused when the id or
    /// app is invalid or the report would be over 4096 bytes.
    pub fn encode(&self) -> Result<Vec<u8>, StatusError> {
        let report = format!("\x1b]7501;{}\x1b\\", self.pairs()?);
        if report.len() > MAX_REPORT_BYTES {
            return Err(StatusError::TooLong(report.len()));
        }
        Ok(report.into_bytes())
    }
}

/// `text` as one clean line: control characters (C0, DEL, and C1, newline
/// and tab among them) become spaces, the ends are trimmed, and it is
/// shortened at a character boundary to at most `max_chars` characters and
/// `max_bytes` bytes of UTF-8.
fn clean_text(text: &str, max_chars: usize, max_bytes: usize) -> String {
    let mut out = String::new();
    let cleaned = text
        .trim()
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch });
    for ch in cleaned.take(max_chars) {
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

/// True for 1 to 32 of `[A-Za-z0-9_.+-]`: an app, or one segment of an id.
fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME_BYTES).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
}

/// True for `segment("/"segment)*`, at most 8 deep and 128 bytes.
fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_BYTES
        && id.split('/').count() <= MAX_ID_LEVELS
        && id.split('/').all(valid_name)
}

/// Standard base64 (RFC 4648, `+` and `/`) with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for (index, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if index <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> shift & 0x3f) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The `pairs` of every OSC 7501 report in `bytes`, in order, ended by
/// `ESC \` or BEL. For tests and tools that read what a program wrote.
pub fn reports_in(bytes: &[u8]) -> Vec<String> {
    const START: &[u8] = b"\x1b]7501;";
    let mut reports = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.windows(START.len()).position(|window| window == START) {
        rest = &rest[at + START.len()..];
        let end = rest.iter().enumerate().find(|&(index, &byte)| {
            byte == 0x07 || (byte == 0x1b && rest.get(index + 1) == Some(&b'\\'))
        });
        let Some((end, _)) = end else { break };
        reports.push(String::from_utf8_lossy(&rest[..end]).into_owned());
        rest = &rest[end..];
    }
    reports
}

/// The value of `key` in a report's `pairs` (as [`reports_in`] returns them),
/// with `title` and `msg` decoded from base64. `None` when the key is absent
/// or its text is not base64 of UTF-8. For tests and tools that read what a
/// program wrote.
pub fn report_value(pairs: &str, key: &str) -> Option<String> {
    let value = pairs
        .split(':')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))?;
    if matches!(key, "title" | "msg") {
        String::from_utf8(unbase64(value)?).ok()
    } else {
        Some(value.to_owned())
    }
}

/// Standard base64 with optional padding, decoded.
fn unbase64(text: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits = 0_u32;
    let mut count = 0;
    let mut bytes = Vec::new();
    for symbol in text.trim_end_matches('=').bytes() {
        let index = ALPHABET.iter().position(|&letter| letter == symbol)?;
        bits = bits << 6 | u32::try_from(index).ok()?;
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from(bits >> count & 0xff).ok()?);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(status: &ProgramStatus) -> String {
        String::from_utf8(status.encode().expect("a valid status")).unwrap()
    }

    #[test]
    fn base64_matches_the_rfc_4648_vectors() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded, "{plain:?}");
        }
        // Every byte value, and the two characters past the letters and digits.
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
        assert_eq!(base64("Läuft ✓".as_bytes()), "TMOkdWZ0IOKckw==");
    }

    #[test]
    fn a_report_is_an_osc_7501_with_keys_in_order() {
        let status = ProgramStatus::new(State::Blocked(Some(BlockedOn::Permission)))
            .with_msg("Allow Bash?")
            .with_title("demo")
            .with_app("demo")
            .with_progress(40)
            .with_id("agent/build");
        assert_eq!(
            report(&status),
            format!(
                "\x1b]7501;state=blocked:id=agent/build:kind=permission:progress=40:app=demo:title={}:msg={}\x1b\\",
                base64(b"demo"),
                base64(b"Allow Bash?")
            )
        );
        assert_eq!(
            report(&ProgramStatus::new(State::Idle)),
            "\x1b]7501;state=idle\x1b\\"
        );
    }

    #[test]
    fn kind_and_progress_go_only_with_the_states_that_take_them() {
        let working = ProgramStatus::new(State::Working).with_progress(150);
        assert_eq!(working.pairs().unwrap(), "state=working:progress=100");
        for state in [State::Idle, State::Done, State::Error] {
            let status = ProgramStatus::new(state).with_progress(50);
            assert!(!status.pairs().unwrap().contains("progress"), "{state:?}");
        }
        let blocked = ProgramStatus::new(State::Blocked(None)).with_progress(0);
        assert_eq!(blocked.pairs().unwrap(), "state=blocked:progress=0");
    }

    #[test]
    fn clear_carries_only_its_id_and_app() {
        let status = ProgramStatus::new(State::Clear)
            .with_app("demo")
            .with_msg("gone")
            .with_title("gone")
            .with_progress(10);
        assert_eq!(status.pairs().unwrap(), "state=clear:app=demo");
        let child = ProgramStatus::new(State::Clear).with_id("agent");
        assert_eq!(child.pairs().unwrap(), "state=clear:id=agent");
    }

    #[test]
    fn control_characters_become_spaces_and_the_ends_are_trimmed() {
        let text = "\t first\nsecond\u{7f}third\u{85}fourth\r\n ";
        assert_eq!(
            clean_text(text, MAX_TEXT_CHARS, MAX_MSG_BYTES),
            "first second third fourth"
        );
        let status = ProgramStatus::new(State::Error).with_msg(text);
        assert_eq!(
            status.pairs().unwrap(),
            format!("state=error:msg={}", base64(b"first second third fourth"))
        );
    }

    #[test]
    fn empty_text_is_left_out() {
        let status = ProgramStatus::new(State::Done)
            .with_msg(" \n ")
            .with_title("");
        assert_eq!(status.pairs().unwrap(), "state=done");
    }

    #[test]
    fn long_text_is_shortened_at_a_character_boundary() {
        let long = "é".repeat(500);
        let msg = clean_text(&long, MAX_TEXT_CHARS, MAX_MSG_BYTES);
        assert_eq!(msg.chars().count(), 200);
        // A title also keeps to 192 bytes: 96 two-byte characters.
        let title = clean_text(&long, MAX_TEXT_CHARS, MAX_TITLE_BYTES);
        assert_eq!(title, "é".repeat(96));
        let status = ProgramStatus::new(State::Working)
            .with_msg(long.clone())
            .with_title(long);
        let pairs = status.pairs().unwrap();
        assert!(pairs.contains(&format!("msg={}", base64(msg.as_bytes()))));
        assert!(pairs.contains(&format!("title={}", base64(title.as_bytes()))));
        // The trim after shortening drops a space the cut left at the end.
        assert_eq!(clean_text("ab cd", 3, 100), "ab");
    }

    #[test]
    fn the_largest_report_keeps_within_every_limit() {
        // Four-byte characters make the longest text: 200 of them.
        let widest = "𝄞".repeat(1000);
        let status = ProgramStatus::new(State::Blocked(Some(BlockedOn::Question)))
            .with_id(vec!["a".repeat(31); 4].join("/"))
            .with_app("a".repeat(32))
            .with_progress(100)
            .with_title(widest.clone())
            .with_msg(widest);
        let bytes = status.encode().unwrap();
        assert!(bytes.len() <= MAX_REPORT_BYTES, "{}", bytes.len());
        let pairs = status.pairs().unwrap();
        let value = |key: &str| {
            pairs
                .split(':')
                .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
                .unwrap()
                .len()
        };
        assert!(value("title") <= 256, "{}", value("title"));
        assert!(value("msg") <= 2732, "{}", value("msg"));
    }

    #[test]
    fn an_invalid_id_or_app_is_refused() {
        let too_deep = ["a"; 9].join("/");
        let too_long = vec!["a".repeat(32); 4].join("/") + "/b";
        for id in [
            "",
            "a//b",
            "/a",
            "a/",
            "has space",
            "colon:x",
            "semi;x",
            &"a".repeat(33),
            &too_deep,
            &too_long,
        ] {
            let status = ProgramStatus::new(State::Idle).with_id(id);
            assert_eq!(
                status.encode(),
                Err(StatusError::InvalidId(id.to_owned())),
                "{id:?}"
            );
        }
        assert!(
            ProgramStatus::new(State::Idle)
                .with_id(["a"; 8].join("/"))
                .encode()
                .is_ok()
        );
        for app in ["", "de mo", "demo=1", "é", &"a".repeat(33)] {
            let status = ProgramStatus::new(State::Idle).with_app(app);
            assert_eq!(
                status.encode(),
                Err(StatusError::InvalidApp(app.to_owned())),
                "{app:?}"
            );
        }
    }

    #[test]
    fn reports_are_found_in_a_byte_stream() {
        let mut bytes = b"text\x1b[0m".to_vec();
        bytes.extend(report(&ProgramStatus::new(State::Working)).bytes());
        bytes.extend(b"\x1b]8;;https://example.com\x1b\\link");
        bytes.extend(b"\x1b]7501;state=done\x07");
        bytes.extend(b"\x1b]7501;state=idle");
        assert_eq!(reports_in(&bytes), ["state=working", "state=done"]);
    }

    #[test]
    fn a_reports_values_are_read_back_with_its_text_decoded() {
        let status = ProgramStatus::new(State::Working)
            .with_id("agent/1")
            .with_app("demo")
            .with_title("qa ✓")
            .with_msg("Write(docs/test-plan.md)");
        let pairs = status.pairs().unwrap();
        assert_eq!(report_value(&pairs, "state").as_deref(), Some("working"));
        assert_eq!(report_value(&pairs, "id").as_deref(), Some("agent/1"));
        assert_eq!(report_value(&pairs, "title").as_deref(), Some("qa ✓"));
        assert_eq!(
            report_value(&pairs, "msg").as_deref(),
            Some("Write(docs/test-plan.md)")
        );
        assert_eq!(report_value(&pairs, "kind"), None);
        // Text that is not base64 of UTF-8 is not read.
        assert_eq!(report_value("state=done:msg=*", "msg"), None);
        assert_eq!(report_value("state=done:msg=/w==", "msg"), None);
    }
}
