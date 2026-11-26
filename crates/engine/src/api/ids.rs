use std::fmt;

use serde::{Deserialize, Serialize};

use super::EngineError;

/// Index into a torrent's file list (same index as librqbit `only_files`).
pub type FileIndex = u32;
pub type QuarantineId = i64;

/// v1 info-hash as 40 lowercase hex chars (contracts.md §2).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct TorrentId(String);

impl TorrentId {
    /// Accepts 40 hex chars (any case) or 32 base32 chars (any case), as used in
    /// `urn:btih:`. Anything else, including v2 `btmh` hashes, is rejected.
    pub fn parse(s: &str) -> Result<Self, EngineError> {
        let bytes = match s.len() {
            40 => data_encoding::HEXLOWER_PERMISSIVE.decode(s.as_bytes()).ok(),
            32 => data_encoding::BASE32
                .decode(s.to_ascii_uppercase().as_bytes())
                .ok(),
            _ => None,
        };
        match bytes {
            Some(b) if b.len() == 20 => Ok(Self(data_encoding::HEXLOWER.encode(&b))),
            _ => Err(EngineError::InvalidInput {
                field: "infoHash",
                reason: "expected a 40-hex or 32-base32 v1 info-hash".into(),
            }),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TorrentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// Validate on the way in: ids from the UI are untrusted input.
impl<'de> Deserialize<'de> for TorrentId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "d016d558f3b9944505ae2a2ea87ec12749f3add9";

    #[test]
    fn hex_is_normalized_to_lowercase() {
        assert_eq!(TorrentId::parse(&HEX.to_uppercase()).unwrap().as_str(), HEX);
    }

    #[test]
    fn base32_maps_to_same_hex() {
        let b32 =
            data_encoding::BASE32.encode(&data_encoding::HEXLOWER.decode(HEX.as_bytes()).unwrap());
        assert_eq!(TorrentId::parse(&b32.to_lowercase()).unwrap().as_str(), HEX);
    }

    #[test]
    fn rejects_garbage() {
        for bad in [
            "",
            "abc",
            &HEX[..39],
            &format!("{HEX}0"),
            "zz16d558f3b9944505ae2a2ea87ec12749f3add9",
        ] {
            assert!(TorrentId::parse(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn deserialize_validates() {
        assert!(serde_json::from_str::<TorrentId>("\"nope\"").is_err());
        assert_eq!(
            serde_json::from_str::<TorrentId>(&format!("\"{HEX}\""))
                .unwrap()
                .as_str(),
            HEX
        );
    }
}
