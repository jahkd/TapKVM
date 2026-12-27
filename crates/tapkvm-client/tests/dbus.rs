//! D213: the D-Bus library of the screen reader support ignores what it does not know
//! in a message, as the D-Bus specification asks. The published version 5.19.0 returns
//! an error and stops reading from the connection (RUSTSEC-2026-0724).
#![cfg(target_os = "linux")]

use zbus::{
    message::Message,
    zvariant::{
        Endian,
        serialized::{Context, Data},
    },
};

/// A signal with these flags and one more header field with the code `extra`.
fn read(flags: u8, extra: Option<u8>) -> zbus::Result<Message> {
    let mut fields: Vec<u8> = vec![];
    let mut add = |code: u8, kind: u8, text: &str| {
        fields.resize(fields.len().next_multiple_of(8), 0);
        fields.extend([code, 1, kind, 0]);
        fields.extend((text.len() as u32).to_le_bytes());
        fields.extend(text.as_bytes());
        fields.push(0);
    };
    add(1, b'o', "/org/example");
    if let Some(code) = extra {
        add(code, b's', "from a newer program");
    }
    add(2, b's', "org.example.Thing");
    add(3, b's', "Changed");
    let mut m = vec![b'l', 4, flags, 1, 0, 0, 0, 0, 1, 0, 0, 0];
    m.extend((fields.len() as u32).to_le_bytes());
    m.extend(fields);
    m.resize(m.len().next_multiple_of(8), 0);
    // SAFETY: the bytes above are a correct message, and a wrong one gives an error.
    unsafe { Message::from_bytes(Data::new(m, Context::new_dbus(Endian::Little, 0))) }
}

fn member(m: zbus::Result<Message>) -> Result<String, String> {
    let m = m.map_err(|e| e.to_string())?;
    let h = m.header();
    assert_eq!(h.path().map(|p| p.as_str()), Some("/org/example"));
    assert_eq!(h.interface().map(|i| i.as_str()), Some("org.example.Thing"));
    Ok(h.member().map(|m| m.to_string()).unwrap_or_default())
}

#[test]
fn a_known_message_is_read() {
    assert_eq!(member(read(1, None)), Ok("Changed".into()));
}

#[test]
fn an_unknown_header_field_is_ignored() {
    for code in [10, 42, 255] {
        assert_eq!(member(read(1, Some(code))), Ok("Changed".into()), "field {code}");
    }
    assert!(read(1, Some(0)).is_err(), "0 is not a field: the message is wrong");
}

#[test]
fn an_unknown_flag_is_ignored() {
    let m = read(0x81, None).expect("a flag of a newer program");
    assert_eq!(m.primary_header().flags().bits(), 1, "the known flag stays");
}
