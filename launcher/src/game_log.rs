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
///
/// Knuth-Morris-Pratt over ASCII-lowercased bytes: O(haystack + needle) even when every
/// window almost matches (a window scan is O(haystack * needle) there). The failure table
/// lives on the stack for needles up to `STACK_NEEDLE` bytes, which covers typed search
/// words, so the ASCII path stays allocation-free; only a longer word takes a
/// needle-sized heap table.
fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    if needle.len() == 1 {
        let wanted = needle[0].to_ascii_lowercase();
        return haystack.iter().any(|&b| b.to_ascii_lowercase() == wanted);
    }
    // Small words take a small table, so a typical search does not zero the full buffer.
    if needle.len() <= 32 {
        let mut pi = [0usize; 32];
        return kmp_contains_ascii_ci(haystack, needle, &mut pi[..needle.len()]);
    }
    const STACK_NEEDLE: usize = 512;
    if needle.len() <= STACK_NEEDLE {
        let mut pi = [0usize; STACK_NEEDLE];
        kmp_contains_ascii_ci(haystack, needle, &mut pi[..needle.len()])
    } else {
        let mut pi = vec![0usize; needle.len()];
        kmp_contains_ascii_ci(haystack, needle, &mut pi)
    }
}

/// KMP scan for [`contains_ascii_ci`]: `pi` is `needle.len()` long and is filled here with,
/// for each needle prefix, the longest proper prefix that is also a suffix of it.
fn kmp_contains_ascii_ci(haystack: &[u8], needle: &[u8], pi: &mut [usize]) -> bool {
    debug_assert_eq!(pi.len(), needle.len());
    pi[0] = 0;
    let mut matched = 0usize;
    for i in 1..needle.len() {
        while matched > 0 && needle[i].to_ascii_lowercase() != needle[matched].to_ascii_lowercase()
        {
            matched = pi[matched - 1];
        }
        if needle[i].to_ascii_lowercase() == needle[matched].to_ascii_lowercase() {
            matched += 1;
        }
        pi[i] = matched;
    }
    let mut matched = 0usize;
    for &b in haystack {
        let c = b.to_ascii_lowercase();
        while matched > 0 && c != needle[matched].to_ascii_lowercase() {
            matched = pi[matched - 1];
        }
        if c == needle[matched].to_ascii_lowercase() {
            matched += 1;
            if matched == needle.len() {
                return true;
            }
        }
    }
    false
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
    names.retain(|n| !n.is_empty());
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
    if word.is_empty() {
        return text;
    }
    // ASCII fast path, as in [`matches`]: the same scan on bytes (see
    // [`replace_word_ascii`]), with no copies of the text until a whole-word match is found.
    if text.is_ascii() && word.is_ascii() {
        return replace_word_ascii(text, word.as_bytes(), with);
    }
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out: Option<String> = None;
    let mut at = 0;
    let mut pos = 0;
    while pos < text.len() {
        // Each character is compared in any case in place, so a character
        // whose case mapping changes its byte length (rare scripts) never
        // shifts the offsets the way a lowercased copy would.
        match matches_at(&text, pos, word) {
            Some(end)
                if !part(text[..pos].chars().next_back()) && !part(text[end..].chars().next()) =>
            {
                match &mut out {
                    Some(s) => {
                        s.push_str(&text[at..pos]);
                        s.push_str(with);
                    }
                    None => {
                        let mut s = String::with_capacity(text.len());
                        s.push_str(&text[..pos]);
                        s.push_str(with);
                        out = Some(s);
                    }
                }
                at = end;
                pos = end;
            }
            _ => {
                pos += text[pos..].chars().next().unwrap().len_utf8();
            }
        }
    }
    match out {
        Some(mut s) => {
            s.push_str(&text[at..]);
            Cow::Owned(s)
        }
        None => text,
    }
}

/// Where `word` ends when it starts at byte `at` of `text`, each character compared in any case.
fn matches_at(text: &str, at: usize, word: &str) -> Option<usize> {
    let mut hay = text[at..].chars();
    let mut end = at;
    for w in word.chars() {
        let h = hay.next()?;
        if h != w && !h.to_lowercase().eq(w.to_lowercase()) {
            return None;
        }
        end += h.len_utf8();
    }
    Some(end)
}

/// [`replace_word`] for ASCII text and word: the same scan on bytes, borrowing `text`
/// unchanged when there is no whole-word match.
fn replace_word_ascii<'a>(text: Cow<'a, str>, word: &[u8], with: &str) -> Cow<'a, str> {
    let part = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let replaced: Option<String> = {
        let bytes = text.as_bytes();
        let mut out: Option<String> = None;
        let mut at = 0;
        let mut pos = 0;
        while pos + word.len() <= bytes.len() {
            let end = pos + word.len();
            let whole = bytes[pos..end].eq_ignore_ascii_case(word)
                && (pos == 0 || !part(bytes[pos - 1]))
                && (end == bytes.len() || !part(bytes[end]));
            if whole {
                match &mut out {
                    Some(s) => {
                        s.push_str(&text[at..pos]);
                        s.push_str(with);
                    }
                    None => {
                        let mut s = String::with_capacity(text.len());
                        s.push_str(&text[..pos]);
                        s.push_str(with);
                        out = Some(s);
                    }
                }
                at = end;
                pos = end;
            } else {
                // Not a whole-word match here: step one byte, so a whole-word
                // match overlapping this one is still found.
                pos += 1;
            }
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
    // A final line without a newline counts as a line too.
    let count = lines.len() + usize::from(!text.is_empty() && !text.ends_with('\n'));
    if count > MAX_LINES {
        start = lines[count - MAX_LINES - 1];
    }
    while text.len() - start > MAX_BYTES {
        match text[start..].find('\n') {
            Some(i) => start += i + 1,
            // One line longer than the byte cap: keep its last MAX_BYTES,
            // starting at the next character boundary.
            None => {
                start = text.len() - MAX_BYTES;
                while !text.is_char_boundary(start) {
                    start += 1;
                }
                break;
            }
        }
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
