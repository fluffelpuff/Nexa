//! Bounded document adapters. The public interchange model is JSON, not host objects.
use crate::Result;
use serde_json::{json, Map, Value as J};

const TOML_DATE: &str = "$toml_datetime";

pub(super) fn input(s: &str) -> Result<()> {
    if s.len() > crate::MAX_TEXT || s.contains('\0') {
        return Err("document input limit or NUL".into());
    }
    Ok(())
}

pub(super) fn output(s: String) -> Result<String> {
    if s.len() > crate::MAX_TEXT {
        return Err("document output limit".into());
    }
    Ok(s)
}

pub(super) fn read_json(s: &str) -> Result<J> {
    input(s)?;
    super::data_formats::validate_profile(s)?;
    enum Frame {
        Array(Vec<J>),
        Object(Map<String, J>, Option<String>),
    }
    let mut p = super::extra::parser(s);
    let mut frames = Vec::new();
    let mut completed: Option<J> = None;
    let value = loop {
        if let Some(value) = completed.take() {
            match frames.last_mut() {
                Some(Frame::Array(items)) => items.push(value),
                Some(Frame::Object(fields, key)) => {
                    fields.insert(key.take().ok_or("invalid JSON object")?, value);
                }
                None => break value,
            }
        }
        p.ws();
        let close_array = matches!(frames.last(), Some(Frame::Array(_))) && p.take(b']');
        let close_object = matches!(frames.last(), Some(Frame::Object(..))) && p.take(b'}');
        if close_array || close_object {
            completed = Some(match frames.pop().ok_or("invalid JSON document")? {
                Frame::Array(items) => J::Array(items),
                Frame::Object(fields, None) => J::Object(fields),
                _ => return Err("invalid JSON document".into()),
            });
            continue;
        }
        match frames.last_mut() {
            Some(Frame::Array(items)) => {
                if !items.is_empty() {
                    p.expect(b',')?;
                }
            }
            Some(Frame::Object(fields, key)) => {
                if !fields.is_empty() {
                    p.expect(b',')?;
                }
                p.ws();
                *key = Some(p.string()?);
                p.ws();
                p.expect(b':')?;
            }
            None => {}
        }
        p.ws();
        match p.s.get(p.p).copied() {
            Some(b'n') => {
                p.literal(b"null")?;
                completed = Some(J::Null);
            }
            Some(b't') => {
                p.literal(b"true")?;
                completed = Some(J::Bool(true));
            }
            Some(b'f') => {
                p.literal(b"false")?;
                completed = Some(J::Bool(false));
            }
            Some(b'"') => {
                completed = Some(J::String(p.string()?));
            }
            Some(b'-' | b'0'..=b'9') => {
                let start = p.p;
                p.number()?;
                let value: J =
                    serde_json::from_slice(&p.s[start..p.p]).map_err(|_| "invalid JSON number")?;
                completed = Some(value);
            }
            Some(b'[') => {
                p.p += 1;
                frames.push(Frame::Array(Vec::new()));
            }
            Some(b'{') => {
                p.p += 1;
                frames.push(Frame::Object(Map::new(), None));
            }
            _ => return Err("invalid JSON document".into()),
        }
    };
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    Ok(value)
}

pub(super) fn write_json(v: &J) -> Result<String> {
    enum Step<'a> {
        Visit(&'a J),
        Fragment(String),
    }
    let mut pending = vec![Step::Visit(v)];
    let mut text = String::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Fragment(fragment) => {
                if fragment.len() > crate::MAX_TEXT.saturating_sub(text.len()) {
                    return Err("document output limit".into());
                }
                text.push_str(&fragment);
            }
            Step::Visit(J::Array(items)) => {
                pending.push(Step::Fragment("]".into()));
                for (i, item) in items.iter().enumerate().rev() {
                    pending.push(Step::Visit(item));
                    if i != 0 {
                        pending.push(Step::Fragment(",".into()));
                    }
                }
                pending.push(Step::Fragment("[".into()));
            }
            Step::Visit(J::Object(fields)) => {
                pending.push(Step::Fragment("}".into()));
                for (i, (key, value)) in fields.iter().enumerate().rev() {
                    pending.push(Step::Visit(value));
                    pending.push(Step::Fragment(":".into()));
                    pending.push(Step::Fragment(
                        serde_json::to_string(key).map_err(|_| "invalid document key")?,
                    ));
                    if i != 0 {
                        pending.push(Step::Fragment(",".into()));
                    }
                }
                pending.push(Step::Fragment("{".into()));
            }
            Step::Visit(value) => {
                pending.push(Step::Fragment(
                    serde_json::to_string(value).map_err(|_| "invalid document value")?,
                ));
            }
        }
    }
    let text = output(text)?;
    super::data_formats::validate_profile(&text)?;
    Ok(text)
}

// Consume parser events directly rather than expanding aliases into a loaded tree.
// This also catches duplicate map keys before insertion.
use yaml_rust2::{
    parser::{Event, Parser},
    scanner::TScalarStyle,
    Yaml, YamlEmitter,
};

type Events = std::iter::Peekable<std::vec::IntoIter<Event>>;
fn yaml_value(events: &mut Events) -> Result<J> {
    enum Frame {
        Array(Vec<J>),
        Object(Map<String, J>, Option<String>),
    }
    fn add(value: J, frames: &mut [Frame], root: &mut Option<J>) -> Result<()> {
        match frames.last_mut() {
            Some(Frame::Array(items)) => items.push(value),
            Some(Frame::Object(fields, key)) => {
                if let Some(name) = key.take() {
                    fields.insert(name, value);
                } else {
                    let J::String(name) = value else {
                        return Err("YAML key must be text".into());
                    };
                    if name == "<<" || fields.contains_key(&name) {
                        return Err("duplicate or merge YAML key".into());
                    }
                    *key = Some(name);
                }
            }
            None => {
                if root.replace(value).is_some() {
                    return Err("invalid YAML document".into());
                }
            }
        }
        Ok(())
    }
    let mut frames = Vec::new();
    let mut root = None;
    loop {
        let event = events.next().ok_or("truncated YAML")?;
        match event {
            Event::Scalar(s, style, 0, None) => {
                let value = if style != TScalarStyle::Plain {
                    J::String(s)
                } else {
                    match Yaml::from_str(&s) {
                        Yaml::Null => J::Null,
                        Yaml::Boolean(b) => J::Bool(b),
                        Yaml::Integer(n) => json!(n),
                        y @ Yaml::Real(_) => {
                            let n = y
                                .as_f64()
                                .and_then(serde_json::Number::from_f64)
                                .ok_or("non-finite YAML number")?;
                            J::Number(n)
                        }
                        Yaml::String(s) => J::String(s),
                        _ => return Err("unsupported YAML scalar".into()),
                    }
                };
                add(value, &mut frames, &mut root)?;
            }
            Event::SequenceStart(0, None) => frames.push(Frame::Array(Vec::new())),
            Event::MappingStart(0, None) => frames.push(Frame::Object(Map::new(), None)),
            Event::SequenceEnd => {
                let Some(Frame::Array(items)) = frames.pop() else {
                    return Err("invalid YAML sequence".into());
                };
                add(J::Array(items), &mut frames, &mut root)?;
            }
            Event::MappingEnd => {
                let Some(Frame::Object(fields, None)) = frames.pop() else {
                    return Err("invalid YAML mapping".into());
                };
                add(J::Object(fields), &mut frames, &mut root)?;
            }
            _ => return Err("YAML aliases, anchors and explicit tags are disabled".into()),
        }
        if frames.is_empty() {
            return root.ok_or_else(|| "invalid YAML document".into());
        }
    }
}

pub(super) fn yaml_parse(s: &str, multi: bool) -> Result<String> {
    input(s)?;
    let mut p = Parser::new_from_str(s);
    let mut tokens = Vec::new();
    loop {
        let (e, _) = p.next_token().map_err(|_| "invalid YAML syntax")?;
        if matches!(e, Event::StreamEnd) {
            break;
        }
        if matches!(
            e,
            Event::Alias(_)
                | Event::Scalar(_, _, 1.., _)
                | Event::Scalar(_, _, _, Some(_))
                | Event::SequenceStart(1.., _)
                | Event::MappingStart(1.., _)
                | Event::SequenceStart(_, Some(_))
                | Event::MappingStart(_, Some(_))
        ) {
            return Err("YAML aliases, anchors and explicit tags are disabled".into());
        }
        tokens.push(e);
    }
    let mut events = tokens.into_iter().peekable();
    if !matches!(events.next(), Some(Event::StreamStart)) {
        return Err("invalid YAML stream".into());
    }
    let mut docs = Vec::new();
    while events.peek().is_some() {
        if !matches!(events.next(), Some(Event::DocumentStart)) {
            return Err("YAML document syntax".into());
        }
        docs.push(yaml_value(&mut events)?);
        if !matches!(events.next(), Some(Event::DocumentEnd)) {
            return Err("invalid YAML document end".into());
        }
    }
    if multi {
        return write_json(&J::Array(docs));
    }
    if docs.len() != 1 {
        return Err("expected one YAML document".into());
    }
    write_json(&docs[0])
}

fn to_yaml(v: J) -> Result<Yaml> {
    enum Step {
        Visit(J),
        Array(usize),
        Object(Vec<String>),
    }
    let mut pending = vec![Step::Visit(v)];
    let mut values = Vec::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(J::Null) => values.push(Yaml::Null),
            Step::Visit(J::Bool(v)) => values.push(Yaml::Boolean(v)),
            Step::Visit(J::Number(n)) => values.push(if let Some(i) = n.as_i64() {
                Yaml::Integer(i)
            } else {
                Yaml::Real(n.to_string())
            }),
            Step::Visit(J::String(s)) => values.push(Yaml::String(s)),
            Step::Visit(J::Array(items)) => {
                pending.push(Step::Array(items.len()));
                for item in items.into_iter().rev() {
                    pending.push(Step::Visit(item));
                }
            }
            Step::Visit(J::Object(fields)) => {
                let (keys, items): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                pending.push(Step::Object(keys));
                for item in items.into_iter().rev() {
                    pending.push(Step::Visit(item));
                }
            }
            Step::Array(count) => {
                let start = values
                    .len()
                    .checked_sub(count)
                    .ok_or("invalid YAML value")?;
                let children = values.split_off(start);
                values.push(Yaml::Array(children));
            }
            Step::Object(keys) => {
                let start = values
                    .len()
                    .checked_sub(keys.len())
                    .ok_or("invalid YAML value")?;
                let fields = keys
                    .into_iter()
                    .zip(values.split_off(start))
                    .map(|(k, v)| (Yaml::String(k), v))
                    .collect();
                values.push(Yaml::Hash(fields));
            }
        }
    }
    values.pop().ok_or_else(|| "invalid YAML value".into())
}

pub(super) fn yaml_encode(s: &str) -> Result<String> {
    let value = read_json(s)?;
    let mut out = String::new();
    YamlEmitter::new(&mut out)
        .dump(&to_yaml(value.clone())?)
        .map_err(|_| "YAML encode failed")?;
    let out = output(out)?;
    // Reject lossy emission, including strings that would be interpreted as scalars.
    let round = read_json(&yaml_parse(&out, false)?).map_err(|_| "YAML round trip failed")?;
    if value != round {
        return Err("YAML round trip would change data".into());
    }
    Ok(out)
}

fn from_toml(v: toml::Value, mut left: usize, tagged: bool) -> Result<J> {
    enum Step {
        Visit(toml::Value),
        Array(usize),
        Object(Vec<String>),
    }
    let mut pending = vec![Step::Visit(v)];
    let mut values = Vec::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(value) => {
                if left == 0 {
                    return Err("TOML complexity limit".into());
                }
                left -= 1;
                match value {
                    toml::Value::String(s) => values.push(J::String(s)),
                    toml::Value::Integer(i) => values.push(json!(i)),
                    toml::Value::Float(f) => values.push(J::Number(
                        serde_json::Number::from_f64(f).ok_or("non-finite TOML number")?,
                    )),
                    toml::Value::Boolean(b) => values.push(J::Bool(b)),
                    toml::Value::Datetime(d) => values.push(if tagged {
                        json!({ (TOML_DATE): d.to_string() })
                    } else {
                        J::String(d.to_string())
                    }),
                    toml::Value::Array(items) => {
                        pending.push(Step::Array(items.len()));
                        for item in items.into_iter().rev() {
                            pending.push(Step::Visit(item));
                        }
                    }
                    toml::Value::Table(fields) => {
                        if fields.contains_key(TOML_DATE) {
                            return Err("reserved TOML datetime key".into());
                        }
                        let (keys, items): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                        pending.push(Step::Object(keys));
                        for item in items.into_iter().rev() {
                            pending.push(Step::Visit(item));
                        }
                    }
                }
            }
            Step::Array(count) => {
                let start = values
                    .len()
                    .checked_sub(count)
                    .ok_or("invalid TOML value")?;
                let children = values.split_off(start);
                values.push(J::Array(children));
            }
            Step::Object(keys) => {
                let start = values
                    .len()
                    .checked_sub(keys.len())
                    .ok_or("invalid TOML value")?;
                let children = values.split_off(start);
                values.push(J::Object(keys.into_iter().zip(children).collect()));
            }
        }
    }
    values.pop().ok_or_else(|| "invalid TOML value".into())
}

pub(super) fn toml_parse(s: &str, tagged: bool) -> Result<String> {
    input(s)?;
    let v = s
        .parse::<toml::Value>()
        .map_err(|_| "invalid TOML syntax")?;
    let left = s.len().saturating_add(1);
    write_json(&from_toml(v, left, tagged)?)
}

fn to_toml(v: J, tagged: bool) -> Result<toml::Value> {
    use toml::Value as T;
    enum Step {
        Visit(J),
        Array(usize),
        Object(Vec<String>),
    }
    let mut pending = vec![Step::Visit(v)];
    let mut values = Vec::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(J::Null) => return Err("TOML has no null value".into()),
            Step::Visit(J::Bool(b)) => values.push(T::Boolean(b)),
            Step::Visit(J::Number(n)) => values.push(if let Some(i) = n.as_i64() {
                T::Integer(i)
            } else {
                T::Float(n.as_f64().ok_or("invalid TOML number")?)
            }),
            Step::Visit(J::String(s)) => values.push(T::String(s)),
            Step::Visit(J::Array(items)) => {
                pending.push(Step::Array(items.len()));
                for item in items.into_iter().rev() {
                    pending.push(Step::Visit(item));
                }
            }
            Step::Visit(J::Object(mut fields)) if fields.contains_key(TOML_DATE) => {
                if !tagged || fields.len() != 1 {
                    return Err("reserved TOML datetime key".into());
                }
                let s = fields
                    .remove(TOML_DATE)
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .ok_or("invalid TOML datetime tag")?;
                values.push(T::Datetime(s.parse().map_err(|_| "invalid TOML datetime")?));
            }
            Step::Visit(J::Object(fields)) => {
                let (keys, items): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                pending.push(Step::Object(keys));
                for item in items.into_iter().rev() {
                    pending.push(Step::Visit(item));
                }
            }
            Step::Array(count) => {
                let start = values
                    .len()
                    .checked_sub(count)
                    .ok_or("invalid TOML value")?;
                let children = values.split_off(start);
                values.push(T::Array(children));
            }
            Step::Object(keys) => {
                let start = values
                    .len()
                    .checked_sub(keys.len())
                    .ok_or("invalid TOML value")?;
                let children = values.split_off(start);
                values.push(T::Table(keys.into_iter().zip(children).collect()));
            }
        }
    }
    values.pop().ok_or_else(|| "invalid TOML value".into())
}

pub(super) fn toml_encode(s: &str, tagged: bool) -> Result<String> {
    let v = to_toml(read_json(s)?, tagged)?;
    if !v.is_table() {
        return Err("TOML root must be a table".into());
    }
    output(toml::to_string_pretty(&v).map_err(|_| "TOML encode failed")?)
}

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn nested_documents_beyond_former_depth_limit() {
        let json = format!("{}1{}", "[".repeat(150), "]".repeat(150));
        let tree = read_json(&json).unwrap();
        assert_eq!(write_json(&tree).unwrap(), json);
        let toml = format!("value = {}1{}", "[".repeat(24), "]".repeat(24));
        assert!(toml_parse(&toml, false).is_ok());
    }

    #[test]
    fn document_payloads_and_structures_use_format_capacity() {
        let input_text = "x".repeat(9000);
        assert!(input(&input_text).is_ok());
        assert_eq!(output(input_text.clone()).unwrap(), input_text);
        let json = format!("[{}]", vec!["0"; 1100].join(","));
        assert_eq!(read_json(&json).unwrap().as_array().unwrap().len(), 1100);
        assert_eq!(
            write_json(&serde_json::from_str::<J>(&json).unwrap()).unwrap(),
            json
        );
    }
}
