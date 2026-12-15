//! What the daemon says to a client whose line it could not read as a
//! request.
//!
//! Two things are owed to that client, and they pull against each other.
//!
//! **An answer it can find.** A reply that carries no request id reaches
//! nobody: the client in this crate matches replies to requests by id, so an
//! error sent under id `0` is logged and the caller waits out its timeout,
//! told nothing. So the line is read a second time, tolerantly, for the one
//! thing needed to address the answer — its `id` — and the error goes back
//! under that id whenever the line holds one.
//!
//! **Nothing of what it sent.** A request can hold a passphrase, a
//! repository password, a token. The parser's own words for what went wrong
//! quote the request: `invalid type: string "hunter2", expected u16`,
//! `unknown variant …`. That text would travel back over the socket into the
//! client's error output and, from there, into logs and bug reports. So the
//! parser's sentence is never passed on. What is said is built here, from a
//! fixed set of sentences and from names this build defines: the frame's own
//! keys, the name of a command this build knows, the name of a field one of
//! its types requires, and what the parser *expected* to find, which is
//! written by this build's types and never by the client. As a last check a
//! sentence that would repeat any text the request held is replaced by one
//! that says nothing at all.
//!
//! Nothing here logs. The line is not kept, and is not returned.

use serde_json::Value;

use super::protocol::{commands, ErrorPayload, RequestId};
use crate::error::ErrorCode;

/// Where a client finds out what this daemon does accept.
const HINT: &str = "Send `{\"cmd\":\"schema\"}` for the accepted requests.";

/// What is said when nothing more can be said safely.
const NO_MORE: &str = "it does not have the form this daemon expects";

/// The answer to a line that could not be read.
#[derive(Debug)]
pub(crate) struct Unread {
    /// The id the line carried, so that the answer reaches whoever is
    /// waiting for it; `0` when the line held none that could be read.
    pub id: RequestId,
    /// What to say.
    pub body: ErrorPayload,
}

/// Why `line` could not be read, said without any of `line`.
///
/// `error` is what the parser said of it. Only its shape is used: which kind
/// of failure it was, and what the parser expected to find.
pub(crate) fn unread(line: &[u8], error: &serde_json::Error) -> Unread {
    let answer = |id: u64, subject: &str, why: &str| Unread {
        id: RequestId(id),
        body: ErrorPayload::new(ErrorCode::Ipc, format!("The {subject} could not be read: {why}."))
            .with_hint(HINT),
    };

    let value: Value = match serde_json::from_slice(line) {
        Ok(value) => value,
        Err(e) => return answer(0, "request", &not_json(&e)),
    };
    let Some(frame) = value.as_object() else {
        return answer(0, "request", "the line is JSON, but not a JSON object");
    };
    let id = frame.get("id").and_then(Value::as_u64).unwrap_or(0);

    let (subject, why) = why(frame, error);
    // Belt and braces. Every sentence above is built from this build's own
    // words; this makes it true whatever a later change to them does.
    let said = format!("The {subject} could not be read: {why}.");
    let plain = format!("The request could not be read: {NO_MORE}.");
    if texts(&value)
        .iter()
        .any(|text| said.contains(text.as_str()) && !plain.contains(text.as_str()))
    {
        return answer(id, "request", NO_MORE);
    }
    answer(id, &subject, &why)
}

/// What is wrong with a line that is not JSON at all: where, never what.
fn not_json(error: &serde_json::Error) -> String {
    use serde_json::error::Category;
    match error.classify() {
        Category::Eof => "the line is not JSON: it ends before it is complete".to_string(),
        _ => format!("the line is not JSON, from its character {} on", error.column()),
    }
}

/// Every piece of text the request held as a value, long enough to be worth
/// keeping out of an answer. The frame's own vocabulary — its `type`, and a
/// command this build knows — is not the client's secret.
fn texts(value: &Value) -> Vec<String> {
    fn walk(value: &Value, into: &mut Vec<String>) {
        match value {
            Value::String(text) if text.chars().count() >= 3 => into.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| walk(item, into)),
            Value::Object(map) => map.values().for_each(|item| walk(item, into)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(value, &mut found);
    let known: Vec<String> = commands().into_iter().map(|c| c.name).collect();
    found.retain(|text| text != "request" && text != "cancel" && !known.contains(text));
    found
}

/// The subject of the sentence and what is wrong, for a line that is a JSON
/// object.
fn why(frame: &serde_json::Map<String, Value>, error: &serde_json::Error) -> (String, String) {
    let request = "request".to_string();
    let fixed = |why: &str| (request.clone(), why.to_string());
    let whole = |key: &str| match frame.get(key) {
        None => Some(format!("it has no `{key}`")),
        Some(value) if !value.is_u64() => {
            Some(format!("its `{key}` is not a whole number that is 0 or more"))
        }
        Some(_) => None,
    };

    match frame.get("type") {
        None => return fixed("it has no `type`, which is `request` or `cancel`"),
        Some(Value::String(kind)) if kind == "request" => {}
        Some(Value::String(kind)) if kind == "cancel" => {
            return match whole("id") {
                Some(why) => (request, why),
                None => fixed(NO_MORE),
            };
        }
        Some(_) => return fixed("its `type` is neither `request` nor `cancel`"),
    }
    if let Some(why) = whole("id") {
        return (request, why);
    }
    if frame.get("protocol").is_some_and(|p| p.as_u64().is_none_or(|n| n > u64::from(u32::MAX))) {
        return fixed("its `protocol` is not a version number");
    }
    let body = match frame.get("body") {
        None => return fixed("it has no `body`"),
        Some(Value::Object(body)) => body,
        Some(_) => return fixed("its `body` is not a JSON object"),
    };
    let command = match body.get("cmd") {
        None => return fixed("its `body` does not name a command (`cmd`)"),
        Some(Value::String(command)) => command,
        Some(_) => return fixed("the command its `body` names (`cmd`) is not text"),
    };
    let Some(spec) = commands().into_iter().find(|spec| spec.name == *command) else {
        return fixed("it names a command this daemon does not know");
    };
    (format!("`{}` request", spec.name), of_the_parser(&error.to_string()))
}

/// What the parser's sentence may be made to say.
///
/// serde writes a failure as one of a few shapes, each of which quotes what
/// it found and then says what it expected. What it found is the client's;
/// what it expected is this build's. Only the second is kept, and only from
/// a sentence of a shape that is known to end with it.
fn of_the_parser(said: &str) -> String {
    let said = without_position(said);

    // Named by this build's own types: a key one of them requires, or allows
    // once.
    for (opening, wording) in [
        ("missing field `", "it has no `{}`"),
        ("duplicate field `", "it gives `{}` more than once"),
    ] {
        if let Some(name) = said.strip_prefix(opening).and_then(|rest| rest.strip_suffix('`')) {
            if is_a_name(name) {
                return wording.replace("{}", name);
            }
        }
    }

    let expected = || {
        said.rsplit_once(", expected ")
            .map(|(_, expected)| expected.strip_prefix("one of ").unwrap_or(expected))
            .filter(|expected| is_plain(expected))
    };
    if let Some(found) = said.strip_prefix("invalid type: ") {
        let kind = FOUND
            .iter()
            .find(|(word, _)| found.starts_with(word))
            .map_or("a value of another kind", |(_, kind)| kind);
        return match expected() {
            Some(expected) => format!("it holds {kind} where {expected} was expected"),
            None => format!("it holds {kind} where something else was expected"),
        };
    }
    if said.starts_with("unknown variant `") {
        return match expected() {
            Some(expected) => {
                format!("it holds a word that is not one of the choices there are ({expected})")
            }
            None => "it holds a word that is not one of the choices there are".to_string(),
        };
    }
    if said.starts_with("invalid value: ") || said.starts_with("invalid length ") {
        return match expected() {
            Some(expected) => format!("it holds a value that is not {expected}"),
            None => "it holds a value that cannot be used there".to_string(),
        };
    }
    if said.starts_with("unknown field `") {
        return "it holds a field this daemon does not know".to_string();
    }
    NO_MORE.to_string()
}

/// How serde names the kind of thing it found, and how that is said here.
/// Matched at the start of what it found, which is where serde puts the kind
/// and before it quotes anything.
const FOUND: &[(&str, &str)] = &[
    ("boolean ", "true or false"),
    ("integer ", "a whole number"),
    ("floating point ", "a number"),
    ("character ", "text"),
    ("string ", "text"),
    ("null", "nothing"),
    ("unit value", "nothing"),
    ("Option value", "a value"),
    ("sequence", "a list"),
    ("map", "an object"),
];

/// A parser's sentence without the place it adds at the end.
fn without_position(said: &str) -> &str {
    let Some((before, place)) = said.rsplit_once(" at line ") else { return said };
    let mut words = place.split(' ');
    let is_number = |word: Option<&str>| {
        word.is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()))
    };
    let line = is_number(words.next());
    let column = words.next() == Some("column") && is_number(words.next());
    if line && column && words.next().is_none() {
        before
    } else {
        said
    }
}

/// A key as this build's types spell one.
fn is_a_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// What a type says it expects: short, and of ordinary characters.
fn is_plain(expected: &str) -> bool {
    !expected.is_empty()
        && expected.len() <= 600
        && expected.chars().all(|c| c == ' ' || c.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::protocol::ClientFrame;

    /// What nobody should ever read back.
    const SECRET: &str = "hunter2-correct-horse";

    /// What the daemon would answer to `line`, which it must not be able to
    /// read.
    fn answer(line: &str) -> Unread {
        let error = serde_json::from_slice::<ClientFrame>(line.as_bytes())
            .expect_err("the line is meant to be one the daemon cannot read");
        unread(line.as_bytes(), &error)
    }

    #[test]
    fn the_answer_goes_back_under_the_id_the_line_carried() {
        for (line, id) in [
            (r#"{"type":"request","id":7,"body":{"cmd":"job.run"}}"#, 7),
            (r#"{"type":"request","id":18446744073709551615,"body":{"cmd":"nope"}}"#, u64::MAX),
            (r#"{"id":41}"#, 41),
            (r#"{"type":"request","id":3}"#, 3),
            (r#"{"type":"nonsense","id":3}"#, 3),
            // Nothing to address an answer to.
            (r#"{"type":"request","id":"seven","body":{"cmd":"ping"}}"#, 0),
            (r#"{"type":"request","id":-1,"body":{"cmd":"ping"}}"#, 0),
            (r#"{"type":"request","id":1.5,"body":{"cmd":"ping"}}"#, 0),
            (r#"{"type":"request","body":{"cmd":"ping"}}"#, 0),
            ("[7]", 0),
            ("7", 0),
            ("not json at all", 0),
        ] {
            let said = answer(line);
            assert_eq!(said.id, RequestId(id), "{line}");
            assert_eq!(said.body.code, ErrorCode::Ipc, "{line}");
            assert!(said.body.message.contains("could not be read: "), "{line}: {:?}", said.body);
            assert!(said.body.hint.as_deref().is_some_and(|h| h.contains("schema")), "{line}");
        }
    }

    #[test]
    fn it_says_what_is_wrong_in_words_of_its_own() {
        for (line, expected) in [
            ("not json at all", "The request could not be read: the line is not JSON, from its character 2 on."),
            (r#"{"type":"request","id":1,"#, "The request could not be read: the line is not JSON: it ends before it is complete."),
            ("null", "The request could not be read: the line is JSON, but not a JSON object."),
            ("{}", "The request could not be read: it has no `type`, which is `request` or `cancel`."),
            (r#"{"type":"nonsense","id":3}"#, "The request could not be read: its `type` is neither `request` nor `cancel`."),
            (r#"{"type":7,"id":3}"#, "The request could not be read: its `type` is neither `request` nor `cancel`."),
            (r#"{"type":"request"}"#, "The request could not be read: it has no `id`."),
            (r#"{"type":"cancel","id":"x"}"#, "The request could not be read: its `id` is not a whole number that is 0 or more."),
            (r#"{"type":"request","id":1}"#, "The request could not be read: it has no `body`."),
            (r#"{"type":"request","id":1,"body":[]}"#, "The request could not be read: its `body` is not a JSON object."),
            (r#"{"type":"request","id":1,"protocol":"one","body":{"cmd":"ping"}}"#, "The request could not be read: its `protocol` is not a version number."),
            (r#"{"type":"request","id":1,"body":{}}"#, "The request could not be read: its `body` does not name a command (`cmd`)."),
            (r#"{"type":"request","id":1,"body":{"cmd":5}}"#, "The request could not be read: the command its `body` names (`cmd`) is not text."),
            (r#"{"type":"request","id":1,"body":{"cmd":"no.such.command"}}"#, "The request could not be read: it names a command this daemon does not know."),
            (r#"{"type":"request","id":2,"body":{"cmd":"job.run"}}"#, "The `job.run` request could not be read: it has no `job`."),
            (r#"{"type":"request","id":2,"body":{"cmd":"job.run","job":"docs","dry_run":"yes"}}"#, "The `job.run` request could not be read: it holds text where a boolean was expected."),
            (r#"{"type":"request","id":2,"body":{"cmd":"job.run","job":["docs"],"dry_run":true}}"#, "The `job.run` request could not be read: it holds a list where a string was expected."),
            (r#"{"type":"request","id":2,"body":{"cmd":"job.history","job":null,"limit":"ten"}}"#, "The `job.history` request could not be read: it holds text where u32 was expected."),
        ] {
            assert_eq!(answer(line).body.message, expected, "{line}");
        }
    }

    /// The property the module exists for: whatever the request held, and
    /// wherever it held it, none of it comes back.
    #[test]
    fn nothing_the_request_held_is_in_the_answer() {
        let s = SECRET;
        let lines = [
            // Where a secret belongs, in a request that is wrong elsewhere.
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"vault.unlock","passphrase":"{s}","extra":["{s}"],"remember":"{s}"}}}}"#
            ),
            // Where a number, a boolean, a list or an object was expected.
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"job.run","job":"docs","dry_run":"{s}"}}}}"#
            ),
            format!(r#"{{"type":"request","id":1,"body":{{"cmd":"job.history","limit":"{s}"}}}}"#),
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"containers.restore","options":"{s}"}}}}"#
            ),
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"containers.restore","options":{{"choice":"{s}"}}}}}}"#
            ),
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"containers.restore","options":{{"ports":[{{"from":"{s}","to":1}}]}}}}}}"#
            ),
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"containers.restore","only":"{s}"}}}}"#
            ),
            // As the command, the type, the id, the protocol, a key.
            format!(r#"{{"type":"request","id":1,"body":{{"cmd":"{s}"}}}}"#),
            format!(r#"{{"type":"{s}","id":1}}"#),
            format!(r#"{{"type":"request","id":"{s}","body":{{"cmd":"ping"}}}}"#),
            format!(r#"{{"type":"request","id":1,"protocol":"{s}","body":{{"cmd":"ping"}}}}"#),
            format!(r#"{{"type":"request","id":1,"body":"{s}"}}"#),
            format!(r#"{{"type":"request","id":1,"body":{{"cmd":"job.run","{s}":true}}}}"#),
            // Made to look like the end of the parser's own sentence.
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"job.history","limit":"x, expected {s}"}}}}"#
            ),
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"job.history","limit":"x, expected {s} at line 1 column 1"}}}}"#
            ),
            format!(
                r#"{{"type":"request","id":1,"body":{{"cmd":"job.run","job":"missing field `{s}`"}}}}"#
            ),
            // In a line that is not JSON at all.
            format!(r#"{{"type":"request","id":1,"body":{{"cmd":"vault.unlock","passphrase":"{s}"#),
            format!("passphrase={s}"),
        ];
        for line in &lines {
            let error = match serde_json::from_slice::<ClientFrame>(line.as_bytes()) {
                Err(error) => error,
                // A request this build can read is not this module's affair.
                Ok(_) => continue,
            };
            let said = unread(line.as_bytes(), &error);
            let all = format!("{said:?}");
            assert!(!all.contains(s), "the answer repeats the request:\n{line}\n{all}");
            assert!(!all.contains("hunter2"), "{line}\n{all}");
            assert!(all.contains("could not be read"), "{line}\n{all}");
        }
        // And the lines above are, all but a few, ones the daemon cannot read:
        // this test would prove nothing of lines it skipped.
        let read = lines
            .iter()
            .filter(|line| serde_json::from_slice::<ClientFrame>(line.as_bytes()).is_ok())
            .count();
        assert!(read <= 2, "{read} of the lines were read after all");
    }

    /// The last check, on its own: a sentence that would repeat text from
    /// the request is not sent, even if every rule above let it through.
    #[test]
    fn text_from_the_request_is_caught_even_where_a_rule_would_pass_it() {
        // `u32` is what the parser expected, and is also what the request
        // held: the sentence that says so would repeat the request.
        let line = r#"{"type":"request","id":4,"body":{"cmd":"job.history","limit":"u32"}}"#;
        let said = answer(line);
        assert_eq!(said.id, RequestId(4));
        assert_eq!(
            said.body.message,
            "The request could not be read: it does not have the form this daemon expects."
        );
        // A word of the frame's own is nobody's secret.
        let line =
            r#"{"type":"request","id":4,"body":{"cmd":"job.run","job":"request","dry_run":3}}"#;
        assert_eq!(
            answer(line).body.message,
            "The `job.run` request could not be read: it holds a whole number where a boolean \
             was expected."
        );
    }

    #[test]
    fn only_the_place_the_parser_adds_is_taken_off_its_sentence() {
        assert_eq!(
            without_position("missing field `job` at line 1 column 40"),
            "missing field `job`"
        );
        assert_eq!(without_position("missing field `job`"), "missing field `job`");
        assert_eq!(without_position("x at line 1 column"), "x at line 1 column");
        assert_eq!(without_position("x at line one column 2"), "x at line one column 2");
        assert_eq!(without_position("x at line 1 column 2 more"), "x at line 1 column 2 more");
        assert_eq!(of_the_parser("missing field `a b`"), NO_MORE);
        assert_eq!(of_the_parser("something a type made up"), NO_MORE);
        assert_eq!(
            of_the_parser("invalid type: map, expected a sequence at line 1 column 9"),
            "it holds an object where a sequence was expected"
        );
        assert_eq!(
            of_the_parser("unknown variant `x`, expected `as_new` or `replace`"),
            "it holds a word that is not one of the choices there are (`as_new` or `replace`)"
        );
        assert_eq!(
            of_the_parser("invalid value: integer `70000`, expected u16"),
            "it holds a value that is not u16"
        );
        assert_eq!(
            of_the_parser("unknown variant `x`, expected one of `a`, `b`, `c`"),
            "it holds a word that is not one of the choices there are (`a`, `b`, `c`)"
        );
    }
}
