//! Minimal MQTT 3.1.1 client for the Home Assistant status card (D43).
//!
//! Only what we need: CONNECT (user/password, last will), PUBLISH QoS 0
//! (retained or not), SUBSCRIBE QoS 0, receiving PUBLISH (QoS 0/1, acked),
//! PINGREQ and DISCONNECT. Written here instead of pulling a full client crate
//! to keep the Pi Zero binary small; encoding/decoding is pure and unit-tested,
//! and the whole client is tested against a real Mosquitto broker (e2e).
//!
//! Plain TCP: the broker is expected on the home network (Home Assistant's
//! Mosquitto add-on listens on 1883).

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_PACKET: usize = 256 * 1024;

pub struct Will<'a> {
    pub topic: &'a str,
    pub payload: &'a [u8],
    pub retain: bool,
}

fn put_str(v: &mut Vec<u8>, s: &[u8]) {
    v.extend_from_slice(&(s.len() as u16).to_be_bytes());
    v.extend_from_slice(s);
}

/// Remaining-length varint (1–4 bytes).
pub fn encode_len(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![first];
    encode_len(body.len(), &mut v);
    v.extend_from_slice(body);
    v
}

pub fn connect(client_id: &str, user: &str, password: &str, keepalive_s: u16, will: Option<&Will>) -> Vec<u8> {
    let mut b = vec![];
    put_str(&mut b, b"MQTT");
    b.push(4); // protocol level 3.1.1
    let mut flags = 0x02u8; // clean session
    if let Some(w) = will {
        flags |= 0x04;
        if w.retain {
            flags |= 0x20;
        }
    }
    if !user.is_empty() {
        flags |= 0x80;
        if !password.is_empty() {
            flags |= 0x40;
        }
    }
    b.push(flags);
    b.extend_from_slice(&keepalive_s.to_be_bytes());
    put_str(&mut b, client_id.as_bytes());
    if let Some(w) = will {
        put_str(&mut b, w.topic.as_bytes());
        put_str(&mut b, w.payload);
    }
    if !user.is_empty() {
        put_str(&mut b, user.as_bytes());
        if !password.is_empty() {
            put_str(&mut b, password.as_bytes());
        }
    }
    packet(0x10, &b)
}

pub fn publish(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let mut b = vec![];
    put_str(&mut b, topic.as_bytes());
    b.extend_from_slice(payload);
    packet(0x30 | u8::from(retain), &b)
}

pub fn subscribe(packet_id: u16, topics: &[&str]) -> Vec<u8> {
    let mut b = packet_id.to_be_bytes().to_vec();
    for t in topics {
        put_str(&mut b, t.as_bytes());
        b.push(0); // QoS 0
    }
    packet(0x82, &b)
}

pub const PINGREQ: [u8; 2] = [0xc0, 0];
pub const DISCONNECT: [u8; 2] = [0xe0, 0];

/// CONNACK return codes (MQTT 3.1.1 §3.2.2.3).
pub fn connack_error(rc: u8) -> &'static str {
    match rc {
        1 => "broker refused: unsupported protocol version",
        2 => "broker refused the client id",
        3 => "broker unavailable",
        4 => "wrong MQTT user name or password",
        5 => "not authorised by the broker (check the MQTT user's permissions)",
        _ => "broker refused the connection",
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Packet {
    ConnAck { rc: u8 },
    Publish { topic: String, payload: Vec<u8>, packet_id: Option<u16> },
    SubAck,
    PingResp,
    Other(u8),
}

/// Parse one packet body given its first byte.
pub fn parse(first: u8, body: &[u8]) -> Result<Packet, String> {
    match first >> 4 {
        2 => Ok(Packet::ConnAck { rc: *body.get(1).ok_or("short CONNACK")? }),
        3 => {
            let qos = (first >> 1) & 3;
            if body.len() < 2 {
                return Err("short PUBLISH".into());
            }
            let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
            let mut i = 2 + tl;
            let topic = String::from_utf8(body.get(2..i).ok_or("short PUBLISH topic")?.to_vec()).map_err(|_| "topic not UTF-8")?;
            let packet_id = if qos > 0 {
                let id = u16::from_be_bytes([*body.get(i).ok_or("no packet id")?, *body.get(i + 1).ok_or("no packet id")?]);
                i += 2;
                Some(id)
            } else {
                None
            };
            Ok(Packet::Publish { topic, payload: body[i..].to_vec(), packet_id })
        }
        9 => Ok(Packet::SubAck),
        13 => Ok(Packet::PingResp),
        t => Ok(Packet::Other(t)),
    }
}

pub struct Client {
    s: TcpStream,
}

impl Client {
    /// Connect and wait for CONNACK (10 s).
    pub async fn connect(host: &str, port: u16, conn: &[u8]) -> Result<Client, String> {
        let s = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect((host, port)))
            .await
            .map_err(|_| format!("{host}:{port}: connection timed out"))?
            .map_err(|e| format!("{host}:{port}: {e}"))?;
        let _ = s.set_nodelay(true);
        let mut c = Client { s };
        c.send(conn).await?;
        match tokio::time::timeout(Duration::from_secs(10), c.read()).await.map_err(|_| "no answer from the broker".to_string())?? {
            Packet::ConnAck { rc: 0 } => Ok(c),
            Packet::ConnAck { rc } => Err(connack_error(rc).into()),
            p => Err(format!("unexpected answer from the broker: {p:?}")),
        }
    }

    pub async fn send(&mut self, b: &[u8]) -> Result<(), String> {
        tokio::time::timeout(Duration::from_secs(10), self.s.write_all(b))
            .await
            .map_err(|_| "send timed out".to_string())?
            .map_err(|e| e.to_string())
    }

    /// Read one packet (used for CONNACK; afterwards a reader task owns the read half).
    pub async fn read(&mut self) -> Result<Packet, String> {
        let (first, body) = read_raw(&mut self.s).await?;
        let p = parse(first, &body)?;
        if let Packet::Publish { packet_id: Some(id), .. } = &p {
            let mut ack = vec![0x40, 2];
            ack.extend_from_slice(&id.to_be_bytes());
            self.send(&ack).await?;
        }
        Ok(p)
    }

    pub fn into_split(self) -> (tokio::net::tcp::OwnedReadHalf, tokio::net::tcp::OwnedWriteHalf) {
        self.s.into_split()
    }
}

/// Read one raw packet (first byte, body). We subscribe with QoS 0, so the
/// broker never sends packets that need an acknowledgement.
pub async fn read_raw<R: AsyncReadExt + Unpin>(r: &mut R) -> Result<(u8, Vec<u8>), String> {
    let first = r.read_u8().await.map_err(|e| format!("broker closed the connection ({e})"))?;
    let mut len = 0usize;
    for i in 0..4 {
        let b = r.read_u8().await.map_err(|e| e.to_string())?;
        len |= ((b & 0x7f) as usize) << (7 * i);
        if b & 0x80 == 0 {
            break;
        }
        if i == 3 {
            return Err("bad packet length".into());
        }
    }
    if len > MAX_PACKET {
        return Err(format!("packet too large ({len} bytes)"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await.map_err(|e| e.to_string())?;
    Ok((first, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_lengths() {
        for (n, want) in [
            (0usize, vec![0u8]),
            (127, vec![0x7f]),
            (128, vec![0x80, 1]),
            (16_383, vec![0xff, 0x7f]),
            (2_097_152, vec![0x80, 0x80, 0x80, 1]),
        ] {
            let mut v = vec![];
            encode_len(n, &mut v);
            assert_eq!(v, want, "{n}");
        }
    }

    #[test]
    fn connect_packet_layout() {
        let w = Will { topic: "a/b", payload: b"offline", retain: true };
        let pw = hex::encode(rand::random::<[u8; 8]>());
        let p = connect("tapkvm", "ha", &pw, 60, Some(&w));
        assert_eq!(p[0], 0x10);
        let body = &p[2..];
        assert_eq!(&body[..7], &[0, 4, b'M', b'Q', b'T', b'T', 4]);
        assert_eq!(body[7], 0x80 | 0x40 | 0x20 | 0x04 | 0x02, "user, password, will retain, will, clean");
        assert_eq!(&body[8..10], &[0, 60]);
        assert_eq!(p.len() - 2, p[1] as usize);
        let anon = connect("tapkvm", &String::default(), &String::default(), 30, None);
        assert_eq!(anon[2 + 7], 0x02, "no credentials, no will");
    }

    #[test]
    fn publish_and_subscribe_round_trip() {
        let p = publish("tapkvm/1/state", b"{}", true);
        assert_eq!(p[0], 0x31);
        match parse(p[0], &p[2..]).unwrap() {
            Packet::Publish { topic, payload, packet_id } => {
                assert_eq!((topic.as_str(), payload.as_slice(), packet_id), ("tapkvm/1/state", &b"{}"[..], None));
            }
            other => panic!("{other:?}"),
        }
        // QoS 1 publish from the broker carries a packet id.
        let mut body = vec![0, 1, b't', 0, 9];
        body.extend_from_slice(b"ON");
        assert_eq!(parse(0x32, &body).unwrap(), Packet::Publish { topic: "t".into(), payload: b"ON".to_vec(), packet_id: Some(9) });
        let s = subscribe(1, &["x/+/set"]);
        assert_eq!(s[0], 0x82);
        assert_eq!(*s.last().unwrap(), 0, "QoS 0");
        assert_eq!(parse(0x20, &[0, 4]).unwrap(), Packet::ConnAck { rc: 4 });
        assert!(parse(0x30, &[0]).is_err());
        assert!(parse(0x30, &[0, 9, b'a']).is_err(), "topic longer than the packet");
        assert!(connack_error(4).contains("password"));
    }
}
