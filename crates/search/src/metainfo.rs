use sha1::{Digest, Sha1};
use sha2::Sha256;
use torrential_core::InfoHash;

use crate::observation::tracker;

/// The info-hash and announce trackers of a `.torrent` file.
pub(crate) struct Torrent {
    pub hash: InfoHash,
    pub trackers: Vec<String>,
}

/// Reads a `.torrent` file's info-hash from the exact bencode bytes of its `info` dictionary,
/// and its `announce` and `announce-list` trackers. `None` when the file is malformed.
pub(crate) fn torrent(bytes: &[u8]) -> Option<Torrent> {
    let mut parser = Parser { bytes, pos: 0, depth: 0 };
    let root = parser.value().ok()?;
    if parser.pos != bytes.len() {
        return None;
    }
    let info = root.get(b"info")?;
    if !matches!(&info.kind, Kind::Dict(_)) {
        return None;
    }
    let mut trackers = Vec::new();
    let mut push = |raw: &[u8]| {
        let Ok(text) = std::str::from_utf8(raw) else { return };
        if let Some(found) = tracker(text)
            && !trackers.contains(&found)
        {
            trackers.push(found);
        }
    };
    if let Some(raw) = root.get(b"announce").and_then(Value::bytes) {
        push(raw);
    }
    if let Some(tiers) = root.get(b"announce-list").and_then(Value::list) {
        for tier in tiers {
            if let Some(list) = tier.list() {
                for item in list {
                    if let Some(raw) = item.bytes() {
                        push(raw);
                    }
                }
            } else if let Some(raw) = tier.bytes() {
                push(raw);
            }
        }
    }
    let v1 = if info.get(b"pieces").is_some() {
        let digest: [u8; 20] = Sha1::digest(info.raw).into();
        Some(digest)
    } else {
        None
    };
    let v2 = if info.get(b"meta version").and_then(Value::int) == Some(2) {
        let digest: [u8; 32] = Sha256::digest(info.raw).into();
        Some(digest)
    } else {
        None
    };
    let hash = match (v1, v2) {
        (Some(v1), Some(v2)) => InfoHash::Hybrid { v1, v2 },
        (Some(v1), None) => InfoHash::V1(v1),
        (None, Some(v2)) => InfoHash::V2(v2),
        (None, None) => return None,
    };
    Some(Torrent { hash, trackers })
}

/// The seeders and leechers an HTTP tracker's scrape reply (BEP 48) gives for `hash`.
pub(crate) fn scraped(bytes: &[u8], hash: &[u8; 20]) -> Option<(u32, u32)> {
    let mut parser = Parser { bytes, pos: 0, depth: 0 };
    let root = parser.value().ok()?;
    let file = root.get(b"files")?.get(hash)?;
    let count = |key: &[u8]| file.get(key).and_then(Value::int).and_then(|n| u32::try_from(n).ok());
    Some((count(b"complete")?, count(b"incomplete").unwrap_or(0)))
}

struct Value<'a> {
    kind: Kind<'a>,
    raw: &'a [u8],
}

enum Kind<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    Dict(Vec<(&'a [u8], Value<'a>)>),
}

impl<'a> Value<'a> {
    fn get(&self, key: &[u8]) -> Option<&Value<'a>> {
        match &self.kind {
            Kind::Dict(entries) => entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn int(&self) -> Option<i64> {
        match &self.kind {
            Kind::Int(n) => Some(*n),
            _ => None,
        }
    }

    fn bytes(&self) -> Option<&'a [u8]> {
        match &self.kind {
            Kind::Bytes(bytes) => Some(*bytes),
            _ => None,
        }
    }

    fn list(&self) -> Option<&[Value<'a>]> {
        match &self.kind {
            Kind::List(values) => Some(values.as_slice()),
            _ => None,
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    const MAX_DEPTH: usize = 64;

    fn value(&mut self) -> Result<Value<'a>, String> {
        let start = self.pos;
        let kind = match self.peek()? {
            b'i' => {
                self.pos += 1;
                Kind::Int(self.int_until(b'e')?)
            }
            b'l' | b'd' => {
                self.depth += 1;
                if self.depth > Self::MAX_DEPTH {
                    return Err("nested too deeply".into());
                }
                let dict = self.peek()? == b'd';
                self.pos += 1;
                let mut entries = Vec::new();
                let mut values = Vec::new();
                while self.peek()? != b'e' {
                    if dict {
                        let key = self.bytes()?;
                        entries.push((key, self.value()?));
                    } else {
                        values.push(self.value()?);
                    }
                }
                self.pos += 1;
                self.depth -= 1;
                if dict { Kind::Dict(entries) } else { Kind::List(values) }
            }
            b'0'..=b'9' => Kind::Bytes(self.bytes()?),
            other => return Err(format!("unexpected byte {other:#04x} at {start}")),
        };
        let raw = &self.bytes[start..self.pos];
        Ok(Value { kind, raw })
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let len = usize::try_from(self.int_until(b':')?).map_err(|_| "negative string length")?;
        let end = self.pos.checked_add(len).filter(|end| *end <= self.bytes.len()).ok_or("string runs past the end")?;
        let out = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn int_until(&mut self, end: u8) -> Result<i64, String> {
        let rest = &self.bytes[self.pos..];
        let len = rest.iter().position(|b| *b == end).ok_or("unterminated number")?;
        let text = std::str::from_utf8(&rest[..len]).map_err(|_| "number is not ASCII")?;
        let n = text.parse().map_err(|_| format!("bad number {text:?}"))?;
        self.pos += len + 1;
        Ok(n)
    }

    fn peek(&self) -> Result<u8, String> {
        self.bytes.get(self.pos).copied().ok_or_else(|| "unexpected end of torrent".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> String {
        format!("{}:{value}", value.len())
    }

    #[test]
    fn reads_a_scrape_reply_for_its_hash() {
        let hash = [7u8; 20];
        let reply =
            [b"d5:filesd20:".as_slice(), &hash, b"d8:completei12e10:downloadedi90e10:incompletei3eeee"].concat();
        assert_eq!(scraped(&reply, &hash), Some((12, 3)));
        assert_eq!(scraped(&reply, &[8; 20]), None);
        assert_eq!(scraped(b"d14:failure reason4:nopee", &hash), None);
        assert_eq!(scraped(&[vec![b'l'; 100], vec![b'e'; 100]].concat(), &hash), None);
    }

    #[test]
    fn reads_the_info_hash_and_trackers_from_a_torrent() {
        let announce = "http://tracker.example/announce";
        let udp = "udp://tracker.example:1337/announce";
        let info = "d6:lengthi4e4:name4:test6:pieces4:xxxxe";
        let mut bytes = String::from("d");
        bytes.push_str(&text("announce"));
        bytes.push_str(&text(announce));
        bytes.push_str(&text("announce-list"));
        bytes.push_str(&format!("l{}e{}ee", format!("l{}e", text(announce)), format!("l{}e", text(udp))));
        bytes.push_str(&text("info"));
        bytes.push_str(info);
        bytes.push('e');
        let bytes = bytes.into_bytes();

        let parsed = torrent(&bytes).expect("a torrent");
        let expected: [u8; 20] = Sha1::digest(info.as_bytes()).into();
        assert_eq!(parsed.hash, InfoHash::V1(expected));
        assert_eq!(parsed.trackers, [announce.to_string(), udp.to_string()]);
        assert!(torrent(b"d4:infoe").is_none());
        assert!(torrent(&[bytes, b"x".to_vec()].concat()).is_none());
    }
}
