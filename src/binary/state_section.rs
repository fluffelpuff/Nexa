//! NXBF .state payload: ordered state declarations and typed initial values.
//! Runtime state management and persistent snapshots are separate from this codec.
use super::*;

// Shared field layout; the writer selects the container's count encoding.
pub(super) fn write_fields(w: &mut Writer, states: &[State]) -> Result<()> {
    w.count(states.len())?;
    for state in states {
        w.name(&state.name)?;
        w.byte(state.storage as u8);
        w.val(&state.initial)?;
    }
    Ok(())
}

pub(super) fn read_fields(r: &mut Reader<'_>) -> Result<Vec<State>> {
    let mut states = Vec::new();
    for _ in 0..r.count(MAX_LOCALS)? {
        let name = r.name()?;
        let storage = match r.byte()? {
            0 => Storage::State,
            1 => Storage::Store,
            2 => Storage::Persist,
            _ => return Err("invalid storage class".into()),
        };
        states.push(State {
            name,
            storage,
            initial: r.val()?,
        });
    }
    Ok(states)
}

/// Append .state using the module-wide tables collected by .link.
pub(super) fn write(w: &mut Writer, states: &[State]) -> Result<()> {
    if !w.1.as_ref().is_some_and(|tables| tables.variable_counts) {
        return Err("NXBF state requires shared NXBF tables".into());
    }
    // State indices in the existing instruction model remain u16.
    if states.len() > MAX_LOCALS {
        return Err("module item limit".into());
    }
    for state in states {
        state.initial.validate_literal()?;
    }
    write_fields(w, states)
}

/// Decode exactly one bounded payload and carry the shared expansion budget
/// forward. Module-level restrictions (e.g. library storage) are verified later.
pub(super) fn decode<'a>(payload: &'a [u8], link: &mut Reader<'a>) -> Result<Vec<State>> {
    if !link
        .tables
        .as_ref()
        .is_some_and(|tables| tables.variable_counts)
    {
        return Err("NXBF state requires shared NXBF tables".into());
    }
    let mut section = Reader::raw(payload);
    section.tables = link.tables.clone();
    section.expanded = link.expanded;
    let states = read_fields(&mut section)?;
    if section.pos != payload.len() {
        return Err("trailing state section bytes".into());
    }
    link.expanded = section.expanded;
    Ok(states)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str, storage: Storage, initial: Value) -> State {
        State {
            name: name.into(),
            storage,
            initial,
        }
    }

    fn payload(states: &[State]) -> (Vec<u8>, Vec<u8>) {
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        write(&mut w, states).unwrap();
        (w.0, w.1.unwrap().encode())
    }

    fn read<'a>(bytes: &'a [u8], tables: &'a [u8]) -> Result<Vec<State>> {
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, tables)?;
        decode(bytes, &mut link)
    }

    #[test]
    fn state_roundtrip_with_shared_types_and_all_storage_classes() {
        let optional = Type::Optional(Arc::new(Type::String));
        let map = Type::Map(Arc::new(Type::Int), Arc::new(optional.clone()));
        let record = Type::Struct("Record".into(), vec![("values".into(), map.clone())].into());
        let value = Value::record(
            record,
            vec![Value::Map(
                map,
                vec![(
                    Value::Int(1),
                    Value::Optional(optional, Some(Arc::new(Value::text("Grüße").unwrap()))),
                )]
                .into(),
            )],
        )
        .unwrap();
        let states = vec![
            state("counter", Storage::State, Value::Int(-42)),
            state("shared", Storage::Store, value),
            state(
                "saved",
                Storage::Persist,
                Value::Error(Some(Arc::from("message"))),
            ),
            state("empty", Storage::State, Value::Error(None)),
        ];
        let (bytes, tables) = payload(&states);
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, &tables).unwrap();
        let budget = link.expanded;
        assert_eq!(decode(&bytes, &mut link).unwrap(), states);
        assert!(link.expanded < budget);
    }

    #[test]
    fn state_variable_counts_and_value_lengths() {
        let (bytes, tables) = payload(&[state(
            "A",
            Storage::Store,
            Value::text(&"x".repeat(256)).unwrap(),
        )]);
        // count, name length, name, storage, type tag, text byte length
        assert_eq!(&bytes[..10], &[0x0b, 1, 0x0b, 1, b'A', 1, 3, 0x22, 0, 1]);
        assert_eq!(
            read(&bytes, &tables).unwrap()[0].initial,
            Value::text(&"x".repeat(256)).unwrap()
        );
        let sequence = Value::Sequence(
            Type::Slice(Arc::new(Type::Byte)),
            vec![Value::Byte(7); 256].into(),
        );
        let states: Vec<_> = (0..256)
            .map(|i| state(&format!("S{i}"), Storage::State, sequence.clone()))
            .collect();
        let (bytes, tables) = payload(&states);
        assert_eq!(&bytes[..3], &[0x22, 0, 1]);
        assert_eq!(read(&bytes, &tables).unwrap(), states);
    }

    #[test]
    fn state_payload_rejects_bad_storage_truncation_and_trailing_bytes() {
        let (bytes, tables) = payload(&[state("A", Storage::State, Value::Byte(7))]);
        for end in 0..bytes.len() {
            assert!(read(&bytes[..end], &tables).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(read(&trailing, &tables).is_err());
        let mut invalid = bytes;
        invalid[5] = 3;
        assert!(read(&invalid, &tables).is_err());
        let (empty, tables) = payload(&[]);
        assert_eq!(empty, [0x0b, 0]);
        assert!(read(&empty, &tables).unwrap().is_empty());
    }
}
