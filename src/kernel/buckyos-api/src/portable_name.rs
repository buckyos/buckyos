//! Portable file names (design/path_usage.md "文件名规则"). A name BuckyOS writes into a
//! Zone data area must be storable unchanged on Linux, macOS and Windows, so a backup
//! made on one host restores on another without renaming anything.
//!
//! `check` applies the rules that look at one name (R1-R6); `conflict` applies R7
//! against the names already in the same directory. `fix` turns any string into a
//! name that passes R1-R6, and `unique` additionally avoids R7 collisions. The TypeScript
//! port is buckyos-websdk `src/portable_name.ts`; both run `tests/portable_name_vectors.json`.
use serde::{Deserialize, Serialize};
use unicode_normalization::{is_nfc, UnicodeNormalization};

/// UTF-8 bytes. Linux and macOS cap a path component at 255 bytes; Windows counts
/// 255 UTF-16 units, which every name within this limit also satisfies.
pub const MAX_NAME_BYTES: usize = 255;

const RESERVED_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
const DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Rule {
    /// Empty, `.`, `..`, or contains `/`, `\` or NUL.
    R1,
    /// Contains a character Windows rejects: `< > : " ? * |` or a control character.
    R2,
    /// Ends with a space or `.`, which Windows silently strips.
    R3,
    /// The part before the first `.` is a Windows device name.
    R4,
    /// Longer than 255 UTF-8 bytes.
    R5,
    /// Not in Unicode NFC.
    R6,
    /// Another name in the directory differs only by case or normalization.
    R7,
}

impl Rule {
    pub fn code(self) -> &'static str {
        match self {
            Rule::R1 => "R1",
            Rule::R2 => "R2",
            Rule::R3 => "R3",
            Rule::R4 => "R4",
            Rule::R5 => "R5",
            Rule::R6 => "R6",
            Rule::R7 => "R7",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Rule::R1 => "name is empty, '.' or '..', or contains '/', '\\' or NUL",
            Rule::R2 => "name contains < > : \" ? * | or a control character",
            Rule::R3 => "name ends with a space or '.'",
            Rule::R4 => "name is a reserved Windows device name",
            Rule::R5 => "name is longer than 255 UTF-8 bytes",
            Rule::R6 => "name is not in Unicode NFC form",
            Rule::R7 => "another name in the same folder differs only by case or Unicode form",
        }
    }
}

fn control(c: char) -> bool {
    (c as u32) < 0x20 || c == '\u{7f}'
}

fn device_stem(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if DEVICE_NAMES.contains(&upper.as_str()) {
        return true;
    }
    let mut chars = upper.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    if prefix != "COM" && prefix != "LPT" {
        return false;
    }
    let rest: Vec<char> = chars.collect();
    rest.len() == 1 && matches!(rest[0], '1'..='9' | '¹' | '²' | '³')
}

/// Rules R1-R6 the name breaks, in order. Empty when the name is portable on its own.
pub fn check(name: &str) -> Vec<Rule> {
    let mut broken = Vec::new();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        broken.push(Rule::R1);
    }
    if name.chars().any(|c| (c != '\0' && control(c)) || "<>:\"|?*".contains(c)) {
        broken.push(Rule::R2);
    }
    if name != "." && name != ".." && (name.ends_with(' ') || name.ends_with('.')) {
        broken.push(Rule::R3);
    }
    if device_stem(name) {
        broken.push(Rule::R4);
    }
    if name.len() > MAX_NAME_BYTES {
        broken.push(Rule::R5);
    }
    if !is_nfc(name) {
        broken.push(Rule::R6);
    }
    broken
}

pub fn is_portable(name: &str) -> bool {
    check(name).is_empty()
}

/// The key two names collide on in a case-insensitive, normalization-insensitive
/// directory (the default on macOS and Windows).
pub fn fold(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

/// R7: the first sibling that collides with `name`. A sibling equal to `name` is the
/// same entry and is skipped.
pub fn conflict<'a, I>(name: &str, siblings: I) -> Option<&'a str>
where
    I: IntoIterator<Item = &'a str>,
{
    let key = fold(name);
    siblings
        .into_iter()
        .find(|other| *other != name && fold(other) == key)
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 16 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn trim_tail(s: &str) -> &str {
    s.trim_end_matches([' ', '.'])
}

/// A name that passes R1-R6. Portable names are returned unchanged.
pub fn fix(name: &str) -> String {
    if is_portable(name) {
        return name.to_string();
    }
    let mut out: String = name
        .nfc()
        .map(|c| {
            if control(c) || RESERVED_CHARS.contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = trim_tail(&out).to_string();
    if out.is_empty() {
        out = "_".into();
    }
    if device_stem(&out) {
        let at = out.find('.').unwrap_or(out.len());
        let stem = out[..at].trim_end_matches(' ');
        out = format!("{stem}_{}", &out[at..]);
    }
    if out.len() > MAX_NAME_BYTES {
        let (stem, ext) = split_extension(&out);
        let stem = trim_tail(truncate(stem, MAX_NAME_BYTES - ext.len()));
        out = if stem.is_empty() {
            trim_tail(truncate(&out, MAX_NAME_BYTES)).to_string()
        } else {
            format!("{stem}{ext}")
        };
    }
    debug_assert!(is_portable(&out), "{out:?}");
    out
}

/// `fix(name)`, then numbered `name (2).ext`, `name (3).ext`, ... until it does not
/// collide with a sibling under R7 or equal one exactly.
pub fn unique<'a, I>(name: &str, siblings: I) -> String
where
    I: IntoIterator<Item = &'a str>,
{
    let taken: std::collections::HashSet<String> = siblings.into_iter().map(fold).collect();
    let base = fix(name);
    if !taken.contains(&fold(&base)) {
        return base;
    }
    let (stem, ext) = split_extension(&base);
    for n in 2.. {
        let suffix = format!(" ({n})");
        let stem = trim_tail(truncate(stem, MAX_NAME_BYTES - ext.len() - suffix.len()));
        let candidate = format!("{stem}{suffix}{ext}");
        if !taken.contains(&fold(&candidate)) {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Vectors {
        check: Vec<CheckCase>,
        fix: Vec<FixCase>,
        conflict: Vec<ConflictCase>,
        unique: Vec<UniqueCase>,
    }
    #[derive(Deserialize)]
    struct CheckCase {
        name: String,
        rules: Vec<Rule>,
    }
    #[derive(Deserialize)]
    struct FixCase {
        name: String,
        fixed: String,
    }
    #[derive(Deserialize)]
    struct ConflictCase {
        name: String,
        siblings: Vec<String>,
        conflict: Option<String>,
    }
    #[derive(Deserialize)]
    struct UniqueCase {
        name: String,
        siblings: Vec<String>,
        unique: String,
    }

    fn vectors() -> Vectors {
        serde_json::from_str(include_str!("../tests/portable_name_vectors.json")).unwrap()
    }

    #[test]
    fn shared_vectors() {
        let v = vectors();
        for case in &v.check {
            assert_eq!(check(&case.name), case.rules, "check {:?}", case.name);
        }
        for case in &v.fix {
            let fixed = fix(&case.name);
            assert_eq!(fixed, case.fixed, "fix {:?}", case.name);
            assert!(is_portable(&fixed), "fix {:?} -> {fixed:?}", case.name);
            assert_eq!(fix(&fixed), fixed);
        }
        for case in &v.conflict {
            let found = conflict(&case.name, case.siblings.iter().map(String::as_str));
            assert_eq!(found, case.conflict.as_deref(), "conflict {:?}", case.name);
        }
        for case in &v.unique {
            let got = unique(&case.name, case.siblings.iter().map(String::as_str));
            assert_eq!(got, case.unique, "unique {:?}", case.name);
        }
    }

    #[test]
    fn every_check_vector_is_fixed_into_a_portable_name() {
        for case in vectors().check {
            let fixed = fix(&case.name);
            assert!(is_portable(&fixed), "{:?} -> {fixed:?}", case.name);
            if case.rules.is_empty() {
                assert_eq!(fixed, case.name);
            }
        }
    }
}
