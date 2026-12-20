//! Bounded CSV records. No file I/O or spreadsheet formula interpretation.
use crate::{Result, FORMAT_COUNT, MAX_TEXT};

fn push_field(row: &mut Vec<String>, field: &mut String) -> Result<()> {
    if row.len() >= FORMAT_COUNT {
        return Err("CSV row exceeds collection format".into());
    }
    row.push(std::mem::take(field));
    Ok(())
}

pub(super) fn decode(text: &str) -> Result<Vec<Vec<String>>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut closed = false;
    let mut at_start = true;
    let mut ended_record = false;
    while let Some(c) = chars.next() {
        ended_record = false;
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            ',' => {
                push_field(&mut row, &mut field)?;
                at_start = true;
                closed = false;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.next() != Some('\n') {
                    return Err("CSV requires CRLF or LF".into());
                }
                push_field(&mut row, &mut field)?;
                rows.push(std::mem::take(&mut row));
                at_start = true;
                closed = false;
                ended_record = true;
            }
            '"' if at_start && !closed => {
                quoted = true;
                at_start = false;
            }
            '"' => return Err("unexpected CSV quote".into()),
            _ if closed => return Err("unexpected text after CSV quote".into()),
            _ => {
                field.push(c);
                at_start = false;
            }
        }
    }
    if quoted {
        return Err("unterminated CSV quote".into());
    }
    if !ended_record {
        push_field(&mut row, &mut field)?;
        rows.push(row);
    }
    Ok(rows)
}

fn append(out: &mut String, c: char) -> Result<()> {
    if out.len() + c.len_utf8() > MAX_TEXT {
        return Err("string size limit".into());
    }
    out.push(c);
    Ok(())
}

pub(super) fn encode(rows: &[Vec<&str>]) -> Result<String> {
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        if row.is_empty() {
            return Err("CSV row must contain a field".into());
        }
        if i != 0 {
            append(&mut out, '\r')?;
            append(&mut out, '\n')?;
        }
        for (j, field) in row.iter().enumerate() {
            if j != 0 {
                append(&mut out, ',')?;
            }
            // Quoting every field gives empty fields and Unicode text one canonical spelling.
            append(&mut out, '"')?;
            for c in field.chars() {
                if c == '"' {
                    append(&mut out, '"')?;
                }
                append(&mut out, c)?;
            }
            append(&mut out, '"')?;
        }
    }
    Ok(out)
}
