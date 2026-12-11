//! A highlighting helper's serving: tdesktop starts `TelegramWidgetHelper` with the argument `highlight` after its
//! channel (`_other/widget_helper.cpp`) for code blocks alone, and [`serve`] tokenizes them with libprisma over the
//! grammars Telegram sends, the `grammars.dat` it ships. The helper reads no file.
//!
//! The wire, on one stream, one message at a time each way, little-endian: every message is a `u32` size of its body,
//! then the body; a string in a body is a `u32` length, then its bytes.
//!
//! - Telegram's opening: its build, then the grammars, two strings, at most [`MAX_OPENING_BYTES`]. Another build ends
//!   the serving before the lockdown; then the lockdown runs and the grammars load, and only then the helper answers
//!   Ready, an empty message. Telegram sends no code before Ready, and the helper reads nothing past the opening
//!   before it, every read being exactly the size, then exactly the body.
//! - Each request: the language, then the code, two UTF-8 strings, at most [`MAX_REQUEST_BYTES`].
//! - Each answer, in the requests' order: a `u32` count of tokens, then each token in libprisma's order (each followed
//!   by its descendants) as its `u32` start and `u32` length in bytes of the code, the `u32` index of the first token
//!   after its descendants, then its type and its alias as strings, both empty for plain text; at most
//!   [`MAX_ANSWER_BYTES`].
//!
//! A message past its bound, cut by the stream's end, that does not decode or holds bytes after its strings, and an
//! answer that would pass its bound end the serving with why, before any of that answer is written; so does a failed
//! lockdown, and grammars that do not load. Nothing is written on a refusal: the stream just ends.

use libprisma::{Highlighter, Token};
use twidget_stream::Stream;

/// The opening's body: the build and the grammars.
pub const MAX_OPENING_BYTES: usize = 4 << 20;
/// A request's body: the language and the code.
pub const MAX_REQUEST_BYTES: usize = 1 << 20;
/// An answer's body: the count and the tokens.
pub const MAX_ANSWER_BYTES: usize = 32 << 20;

/// Bytes of Telegram's build a refusal quotes, as the widget serving's.
const QUOTED_BYTES: usize = 64;
/// A token's five `u32`s in an answer: start, length, end and its two strings' lengths.
const TOKEN_BYTES: usize = 5 * 4;

/// `WidgetHelper::Serve` in a highlighting helper: the stream served until it ends, on the calling thread; why it
/// ended (empty when it ended as it should). `build` is this end's build, `lockdown` runs once the opening's build is
/// this one and says why it could not lock the process down (empty when it did).
pub fn serve(stream: &dyn Stream, build: &[u8], lockdown: &dyn Fn() -> Vec<u8>) -> Vec<u8> {
    let opening = match read_message(stream, MAX_OPENING_BYTES) {
        Ok(Some(body)) => body,
        Ok(None) => return Vec::new(),
        Err(why) => return why,
    };
    let Some((theirs, grammars)) = two_strings(&opening) else {
        return b"an opening that does not decode".to_vec();
    };
    if theirs != build {
        return [&b"build "[..], &in_quotes(theirs), b", this end's is ", &in_quotes(build)].concat();
    }
    let why = lockdown();
    if !why.is_empty() {
        return why;
    }
    let highlighter = match Highlighter::new(grammars) {
        Ok(highlighter) => highlighter,
        Err(error) => return error.to_string().into_bytes(),
    };
    drop(opening);
    if !stream.write(&0u32.to_le_bytes()) {
        return Vec::new();
    }
    loop {
        let request = match read_message(stream, MAX_REQUEST_BYTES) {
            Ok(Some(body)) => body,
            Ok(None) => return Vec::new(),
            Err(why) => return why,
        };
        let Some((language, code)) = two_strings(&request) else {
            return b"a request that does not decode".to_vec();
        };
        let (Ok(language), Ok(code)) = (std::str::from_utf8(language), std::str::from_utf8(code)) else {
            return b"a request that is not UTF-8".to_vec();
        };
        let Some(answer) = answer(&highlighter.tokenize(code, language)) else {
            return format!("an answer past the bound of {MAX_ANSWER_BYTES} bytes").into_bytes();
        };
        if !stream.write(&answer) {
            return Vec::new();
        }
    }
}

/// Fills `out` from the stream and reads nothing past it: how many bytes came before the stream ended.
fn read_exact(stream: &dyn Stream, out: &mut [u8]) -> usize {
    let mut filled = 0;
    while filled < out.len() {
        let read = stream.read(&mut out[filled..]);
        if read == 0 {
            break;
        }
        filled += read;
    }
    filled
}

/// The next message's body: None when the stream ended between messages; why when it ended inside one, or when its
/// size passes `bound`, which is refused before its body is read or allocated.
fn read_message(stream: &dyn Stream, bound: usize) -> Result<Option<Vec<u8>>, Vec<u8>> {
    let mut size = [0u8; 4];
    match read_exact(stream, &mut size) {
        0 => return Ok(None),
        4 => {}
        _ => return Err(b"the stream ended inside a message's size".to_vec()),
    }
    let size = u32::from_le_bytes(size) as usize;
    if size > bound {
        return Err(format!("a message of {size} bytes, past the bound of {bound}").into_bytes());
    }
    let mut body = vec![0; size];
    if read_exact(stream, &mut body) != size {
        return Err(b"the stream ended inside a message".to_vec());
    }
    Ok(Some(body))
}

/// The string at the front of `body` and what follows it; None when `body` is too short for it.
fn take_str(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = body.split_first_chunk::<4>()?;
    rest.split_at_checked(u32::from_le_bytes(*length) as usize)
}

/// The two strings of a body with nothing after them.
fn two_strings(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let (first, rest) = take_str(body)?;
    let (second, rest) = take_str(rest)?;
    rest.is_empty().then_some((first, second))
}

/// `s` quoted, cut at [`QUOTED_BYTES`] (widget-sandbox's `server/src/serve.rs`).
fn in_quotes(s: &[u8]) -> Vec<u8> {
    [&b"\""[..], &s[..s.len().min(QUOTED_BYTES)], if s.len() > QUOTED_BYTES { b"...\"" } else { b"\"" }].concat()
}

/// A token's type and alias, both empty for plain text.
fn names<'h>(token: &Token<'h>) -> (&'h str, &'h str) {
    token.syntax.map_or(("", ""), |syntax| (syntax.name, syntax.alias))
}

/// The whole answer of `tokens`, size first; None when its body would pass [`MAX_ANSWER_BYTES`]. Every value fits a
/// `u32`: the code's offsets are within a request and the rest within the answer.
fn answer(tokens: &[Token]) -> Option<Vec<u8>> {
    // Every addition is checked against what is left of the bound, so nothing wraps, on 32-bit targets too.
    let mut size = 4;
    for token in tokens {
        let (name, alias) = names(token);
        for bytes in [TOKEN_BYTES, name.len(), alias.len()] {
            if bytes > MAX_ANSWER_BYTES - size {
                return None;
            }
            size += bytes;
        }
    }
    let mut out = Vec::with_capacity(4 + size);
    let mut put = |value: usize, bytes: &[u8]| {
        out.extend_from_slice(&(value as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    };
    put(size, &[]);
    put(tokens.len(), &[]);
    for token in tokens {
        let (name, alias) = names(token);
        put(token.start, &[]);
        put(token.len, &[]);
        put(token.end, &[]);
        put(name.len(), name.as_bytes());
        put(alias.len(), alias.as_bytes());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libprisma::Syntax;
    use std::sync::Mutex;

    /// Telegram's end: the bytes it queued, drained exactly as read, and what the helper wrote.
    #[derive(Default)]
    struct Script {
        input: Mutex<Vec<u8>>,
        output: Mutex<Vec<u8>>,
    }

    impl Script {
        fn new(input: Vec<u8>) -> Script {
            Script { input: Mutex::new(input), ..Script::default() }
        }
    }

    impl Stream for Script {
        fn read(&self, out: &mut [u8]) -> usize {
            let mut input = self.input.lock().unwrap();
            let n = out.len().min(input.len());
            out[..n].copy_from_slice(&input[..n]);
            input.drain(..n);
            n
        }
        fn write(&self, bytes: &[u8]) -> bool {
            self.output.lock().unwrap().extend_from_slice(bytes);
            true
        }
        fn shutdown(&self) {}
    }

    fn framed(body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32).to_le_bytes()[..], body].concat()
    }

    fn strings(strings: &[&[u8]]) -> Vec<u8> {
        strings.iter().flat_map(|s| [&(s.len() as u32).to_le_bytes()[..], s].concat()).collect()
    }

    fn grammars() -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../libprisma/libprisma/grammars.dat")).expect("libprisma's grammars")
    }

    fn token<'a>(start: usize, len: usize, name: &'a str, alias: &'a str, end: usize) -> Token<'a> {
        Token { start, len, syntax: (!name.is_empty()).then_some(Syntax { name, alias }), end }
    }

    #[test]
    fn a_size_past_its_bound_is_refused_before_its_body() {
        let stream = Script::new(((MAX_REQUEST_BYTES + 1) as u32).to_le_bytes().to_vec());
        let why = read_message(&stream, MAX_REQUEST_BYTES).unwrap_err();
        assert_eq!(why, format!("a message of {} bytes, past the bound of {MAX_REQUEST_BYTES}", MAX_REQUEST_BYTES + 1).into_bytes());
        let stream = Script::new(u32::MAX.to_le_bytes().to_vec());
        assert!(read_message(&stream, MAX_OPENING_BYTES).is_err());
    }

    #[test]
    fn messages_are_read_exactly_and_cut_ones_refused() {
        let body = strings(&[b"a", b"b"]);
        let stream = Script::new([framed(&body), vec![9, 9]].concat());
        assert_eq!(read_message(&stream, 64), Ok(Some(body)));
        assert_eq!(*stream.input.lock().unwrap(), [9, 9], "nothing read past the message");
        assert_eq!(read_message(&stream, 64), Err(b"the stream ended inside a message's size".to_vec()));
        assert_eq!(read_message(&Script::new(Vec::new()), 64), Ok(None));
        let mut cut = framed(b"abc");
        cut.pop();
        assert_eq!(read_message(&Script::new(cut), 64), Err(b"the stream ended inside a message".to_vec()));
    }

    #[test]
    fn bodies_are_two_strings_and_nothing_after() {
        assert_eq!(two_strings(&strings(&[b"js", b"x"])), Some((&b"js"[..], &b"x"[..])));
        assert_eq!(two_strings(&strings(&[b"", b""])), Some((&b""[..], &b""[..])));
        assert_eq!(two_strings(&strings(&[b"js"])), None);
        assert_eq!(two_strings(&strings(&[b"js", b"x", b""])), None, "a third string");
        assert_eq!(two_strings(&[strings(&[b"js", b"x"]), vec![0]].concat()), None, "a byte after the strings");
        let mut long = strings(&[b"js", b"x"]);
        long[6] = 2;
        assert_eq!(two_strings(&long), None, "a length past the body");
        assert_eq!(two_strings(&[0xff, 0xff, 0xff, 0xff]), None);
    }

    #[test]
    fn answers_hold_every_field_in_order() {
        let tokens = [token(0, 6, "keyword", "", 1), token(6, 4, "", "", 4), token(6, 2, "string", "str", 3), token(8, 2, "", "", 3)];
        let mut expected = Vec::new();
        for value in [0, 6, 1, 7] {
            expected.extend_from_slice(&u32::to_le_bytes(value));
        }
        expected.extend_from_slice(b"keyword");
        for value in [0, 6, 4, 4, 0, 0, 6, 2, 3, 6] {
            expected.extend_from_slice(&u32::to_le_bytes(value));
        }
        expected.extend_from_slice(b"string");
        expected.extend_from_slice(&3u32.to_le_bytes());
        expected.extend_from_slice(b"str");
        for value in [8, 2, 3, 0, 0] {
            expected.extend_from_slice(&u32::to_le_bytes(value));
        }
        let body = [&4u32.to_le_bytes()[..], &expected].concat();
        assert_eq!(answer(&tokens), Some([&(body.len() as u32).to_le_bytes()[..], &body].concat()));
        assert_eq!(answer(&[]), Some([4, 0, 0, 0, 0, 0, 0, 0].to_vec()));
    }

    #[test]
    fn an_answer_is_refused_past_its_bound_and_not_at_it() {
        let big = "k".repeat(1 << 20);
        let mut tokens: Vec<Token> = (0..31).map(|_| token(0, 1, &big, "", 1)).collect();
        let last = MAX_ANSWER_BYTES - 4 - 32 * TOKEN_BYTES - 31 * big.len();
        tokens.push(token(0, 1, &big[..last], "", 1));
        let at = answer(&tokens).expect("an answer at its bound");
        assert_eq!(at.len(), 4 + MAX_ANSWER_BYTES);
        assert_eq!(at[..4], (MAX_ANSWER_BYTES as u32).to_le_bytes());
        tokens.push(token(0, 0, "", "", 1));
        assert_eq!(answer(&tokens), None);
        let past: Vec<Token> = (0..40).map(|_| token(0, 1, &big, &big, 1)).collect();
        assert_eq!(answer(&past), None);
    }

    #[test]
    fn requests_that_break_the_wire_end_the_serving_after_ready() {
        let opening = framed(&strings(&[b"1", &grammars()]));
        let not_utf8 = framed(&strings(&[b"js", b"\xff"]));
        let one_string = framed(&strings(&[b"js"]));
        let trailing = framed(&[strings(&[b"js", b"x"]), vec![0]].concat());
        let oversized = ((MAX_REQUEST_BYTES + 1) as u32).to_le_bytes().to_vec();
        let mut cut = framed(&strings(&[b"js", b"return 1;"]));
        cut.pop();
        let cases: [(&[u8], &[u8]); 5] = [
            (&not_utf8, b"a request that is not UTF-8"),
            (&one_string, b"a request that does not decode"),
            (&trailing, b"a request that does not decode"),
            (&oversized, b"a message of 1048577 bytes, past the bound of 1048576"),
            (&cut, b"the stream ended inside a message"),
        ];
        for (request, why) in cases {
            let stream = Script::new([&opening[..], request].concat());
            assert_eq!(serve(&stream, b"1", &Vec::<u8>::new), why);
            assert_eq!(*stream.output.lock().unwrap(), [0; 4], "Ready alone");
        }
    }
}
