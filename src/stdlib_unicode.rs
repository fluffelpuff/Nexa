//! Bounded Unicode operations; no locale or host ICU dependency.
use crate::{data::MAX_COLLECTION, Result, MAX_TEXT};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn normalize(s: &str, form: u8) -> Result<String> {
    fn collect(iter: impl Iterator<Item = char>) -> Result<String> {
        let mut out = String::new();
        for c in iter {
            let mut buf = [0; 4];
            let encoded = c.encode_utf8(&mut buf);
            if out.len() + encoded.len() > MAX_TEXT {
                return Err("Unicode output limit".into());
            }
            out.push_str(encoded);
        }
        Ok(out)
    }
    match form {
        0 => collect(s.nfc()),
        1 => collect(s.nfd()),
        2 => collect(s.nfkc()),
        3 => collect(s.nfkd()),
        _ => Err("invalid normalization form".into()),
    }
}

pub(super) fn graphemes(s: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for g in s.graphemes(true) {
        if out.len() >= MAX_COLLECTION {
            return Err("grapheme count limit".into());
        }
        out.push(g.to_owned());
    }
    Ok(out)
}

pub(super) fn class(s: &str, kind: u8) -> bool {
    let mut c = s.chars();
    let Some(x) = c.next() else {
        return false;
    };
    if c.next().is_some() {
        return false;
    }
    match kind {
        0 => x.is_alphabetic(),
        1 => x.is_numeric(),
        2 => x.is_whitespace(),
        3 => x.is_control(),
        _ => false,
    }
}

// Default full, non-Turkic folding, with compiled Unicode tables on both targets.
pub(super) fn case_fold(s: &str) -> Result<String> {
    let out = icu_casemap::CaseMapper::new().fold_string(s).into_owned();
    if out.len() > MAX_TEXT {
        return Err("Unicode output limit".into());
    }
    Ok(out)
}
