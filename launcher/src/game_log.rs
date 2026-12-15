//! The game's log as the console shows it, and sharing it.
//!
//! Sharing uploads the log to mclo.gs, and only when the player asks (a click, or `logs share`).
//! mclo.gs is a paste service made for Minecraft logs by Aternos: no account, links expire after
//! 90 days unread, and the uploader gets a token that deletes the paste. Before anything leaves
//! the computer, [`private`] takes out the player's home folder, their user name and their
//! account names.
use std::borrow::Cow;
use std::path::Path;

/// mclo.gs's API; `HORIZON_LAUNCHER_PASTE_URL` points it elsewhere for tests.
const API: &str = "https://api.mclo.gs/1";
const PASTE_ENV: &str = "HORIZON_LAUNCHER_PASTE_URL";
/// mclo.gs keeps at most 25,000 lines and 10 MiB: the end of a longer log is sent.
const MAX_LINES: usize = 25_000;
const MAX_BYTES: usize = 10 << 20;

fn api() -> String {
    std::env::var(PASTE_ENV)
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| API.into())
}

/// Whether a console line matches the search: every word, in any case.
pub fn matches(line: &str, search: &str) -> bool {
    let mut words = search.split_whitespace();
    let Some(first) = words.next() else {
        return true;
    };
    // ASCII is the common case (game logs, typed searches) and `to_lowercase` on ASCII is
    // ASCII lowercasing, so a byte-wise case-insensitive search is the same test with no
    // allocation per line. Anything else takes the general Unicode path.
    if line.is_ascii() && search.is_ascii() {
        return contains_ascii_ci(line.as_bytes(), first.as_bytes())
            && words.all(|w| contains_ascii_ci(line.as_bytes(), w.as_bytes()));
    }
    let line = line.to_lowercase();
    line.contains(&first.to_lowercase()) && words.all(|w| line.contains(&w.to_lowercase()))
}

/// Whether `haystack` contains `needle`, ASCII case aside. `needle` is a search word, never
/// empty.
fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    needle.len() <= haystack.len()
        && haystack
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}

/// The names to take out of a log: the account names, the offline player name kept in each game
/// folder (`horizon-player.txt`), and the computer's user name.
pub fn names(homes: &[&Path]) -> Vec<String> {
    let accounts = crate::account::Accounts::load();
    let mut names: Vec<String> = accounts.accounts.into_iter().map(|a| a.name).collect();
    for home in homes {
        if let Ok(name) = std::fs::read_to_string(home.join("horizon-player.txt")) {
            names.push(name.trim().to_string());
        }
    }
    for var in ["USER", "USERNAME"] {
        if let Ok(user) = std::env::var(var) {
            names.push(user);
        }
    }
    if let Some(user) =
        dirs::home_dir().and_then(|h| h.file_name().map(|n| n.to_string_lossy().into_owned()))
    {
        names.push(user);
    }
    names.retain(|n| n.chars().count() >= 3);
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    names.dedup();
    names
}

/// The log without the home folder (`~` instead, with either slash) and without `names` (each
/// becomes `<player>`), as whole words in any case.
pub fn private(text: &str, home: Option<&Path>, names: &[String]) -> String {
    // Borrowed until something actually changes: a name that never occurs in the log must
    // not cost a copy of the whole log per name.
    let mut out: Cow<'_, str> = Cow::Borrowed(text);
    if let Some(home) = home
        .map(|h| h.to_string_lossy().into_owned())
        .filter(|h| h.len() > 1)
    {
        out = replace_all(out, &home, "~");
        out = replace_all(out, &home.replace('\\', "/"), "~");
        out = replace_all(out, &home.replace('/', "\\"), "~");
    }
    for name in names {
        out = replace_word(out, name, "<player>");
    }
    out.into_owned()
}

/// `text.replace(from, to)`, borrowing `text` unchanged when `from` never occurs in it.
fn replace_all<'a>(text: Cow<'a, str>, from: &str, to: &str) -> Cow<'a, str> {
    if from.is_empty() || !text.contains(from) {
        text
    } else {
        Cow::Owned(text.replace(from, to))
    }
}

/// Replaces `word` (any case) where it isn't part of a longer name.
fn replace_word<'a>(text: Cow<'a, str>, word: &str, with: &str) -> Cow<'a, str> {
    // ASCII fast path, as in [`matches`]: the same whole-word test on bytes, no copies of
    // the text until a whole-word match is found.
    if !word.is_empty() && text.is_ascii() && word.is_ascii() {
        return replace_word_ascii(text, word.as_bytes(), with);
    }
    let lower = text.to_lowercase();
    let find = word.to_lowercase();
    if find.is_empty() || lower.len() != text.len() {
        // A case change that moves bytes (rare scripts): exact matches only.
        return Cow::Owned(text.replace(word, with));
    }
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(i) = lower[at..].find(&find).map(|i| i + at) {
        let end = i + find.len();
        if part(text[..i].chars().next_back()) || part(text[end..].chars().next()) {
            out.push_str(&text[at..end]);
        } else {
            out.push_str(&text[at..i]);
            out.push_str(with);
        }
        at = end;
    }
    out.push_str(&text[at..]);
    Cow::Owned(out)
}

/// [`replace_word`] for ASCII text and word: byte-wise case-insensitive, borrowing `text`
/// unchanged when there is no whole-word match.
fn replace_word_ascii<'a>(text: Cow<'a, str>, word: &[u8], with: &str) -> Cow<'a, str> {
    let part = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let replaced: Option<String> = {
        let bytes = text.as_bytes();
        let mut out: Option<String> = None;
        let mut at = 0;
        while at + word.len() <= bytes.len() {
            let Some(i) = (at..=bytes.len() - word.len())
                .find(|&i| bytes[i..i + word.len()].eq_ignore_ascii_case(word))
            else {
                break;
            };
            let end = i + word.len();
            let whole =
                (i == 0 || !part(bytes[i - 1])) && (end == bytes.len() || !part(bytes[end]));
            match &mut out {
                Some(s) => {
                    if whole {
                        s.push_str(&text[at..i]);
                        s.push_str(with);
                    } else {
                        s.push_str(&text[at..end]);
                    }
                }
                None if whole => {
                    let mut s = String::with_capacity(text.len());
                    s.push_str(&text[..i]);
                    s.push_str(with);
                    out = Some(s);
                }
                None => {}
            }
            at = end;
        }
        out.map(|mut s| {
            s.push_str(&text[at..]);
            s
        })
    };
    match replaced {
        Some(s) => Cow::Owned(s),
        None => text,
    }
}

/// The end of the log that fits what mclo.gs keeps.
pub fn fit(text: &str) -> &str {
    let mut start = 0;
    let lines: Vec<usize> = text.match_indices('\n').map(|(i, _)| i + 1).collect();
    if lines.len() > MAX_LINES {
        start = lines[lines.len() - MAX_LINES - 1];
    }
    while text.len() - start > MAX_BYTES {
        start = text[start..]
            .find('\n')
            .map_or(text.len(), |i| start + i + 1);
    }
    &text[start..]
}

/// A shared log: its page, and what deletes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub url: String,
    pub id: String,
    pub token: String,
}

/// Uploads `text` (already [`private`]) and returns its link.
pub fn share(text: &str) -> Result<Shared, String> {
    let body = serde_json::json!({ "content": fit(text), "source": "Horizon launcher" });
    let answer: serde_json::Value = ureq::post(&format!("{}/log", api()))
        .send_json(body)
        .map_err(|e| format!("mclo.gs didn't take the log: {e}"))?
        .into_json()
        .map_err(|e| format!("mclo.gs answered something unexpected: {e}"))?;
    let field = |k: &str| answer[k].as_str().map(str::to_string);
    match (
        answer["success"].as_bool(),
        field("url"),
        field("id"),
        field("token"),
    ) {
        (Some(true), Some(url), Some(id), Some(token)) => Ok(Shared { url, id, token }),
        _ => Err(format!(
            "mclo.gs didn't take the log: {}",
            field("error").unwrap_or_else(|| "no reason given".into())
        )),
    }
}

/// Deletes a log shared from here.
pub fn unshare(shared: &Shared) -> Result<(), String> {
    ureq::delete(&format!("{}/log/{}", api(), shared.id))
        .set("Authorization", &format!("Bearer {}", shared.token))
        .call()
        .map_err(|e| format!("mclo.gs didn't delete it: {e}"))?;
    Ok(())
}

#[cfg(test)]
#[path = "game_log/tests.rs"]
mod tests;
