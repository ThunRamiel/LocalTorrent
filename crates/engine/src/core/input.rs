//! Validation of `AddSource` input at the engine boundary (contracts.md §3).

use crate::api::{CoreError, EngineError, TorrentId};

pub(super) const MAX_TORRENT_FILE: usize = 10 * 1024 * 1024;

#[derive(Debug)]
pub(super) struct ParsedMagnet {
    pub id: TorrentId,
    pub name: Option<String>,
    pub trackers: Vec<String>,
}

impl ParsedMagnet {
    /// The magnet handed to librqbit: info-hash and trackers only (no `so=`, no `dn=`).
    pub fn uri(&self) -> String {
        let mut q = url::form_urlencoded::Serializer::new(String::new());
        q.append_pair("xt", &format!("urn:btih:{}", self.id));
        for tr in &self.trackers {
            q.append_pair("tr", tr);
        }
        format!("magnet:?{}", q.finish())
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> EngineError {
    EngineError::InvalidInput {
        field,
        reason: reason.into(),
    }
}

/// Accepts `magnet:?...xt=urn:btih:<hash>...` or a bare 40-hex / 32-base32 hash.
/// Everything else (notably `http(s)` URLs, which librqbit would fetch) is rejected.
pub(super) fn parse_magnet(s: &str) -> Result<ParsedMagnet, EngineError> {
    let s = s.trim();
    if matches!(s.len(), 32 | 40)
        && let Ok(id) = TorrentId::parse(s)
    {
        return Ok(ParsedMagnet {
            id,
            name: None,
            trackers: vec![],
        });
    }
    if !s
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("magnet:?"))
    {
        return Err(invalid("magnet", "expected a magnet link or an info-hash"));
    }
    let url = url::Url::parse(s).map_err(|e| invalid("magnet", e.to_string()))?;
    let (mut id, mut v2, mut name, mut trackers) = (None, false, None, vec![]);
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "xt" => {
                if let Some(h) = v.strip_prefix("urn:btih:") {
                    id.get_or_insert(TorrentId::parse(h)?);
                } else if v.starts_with("urn:btmh:") {
                    v2 = true;
                }
            }
            "tr" => trackers.push(v.into_owned()),
            "dn" if !v.is_empty() => name = Some(v.into_owned()),
            // `so=` and everything else are ignored on purpose (§3).
            _ => {}
        }
    }
    match id {
        Some(id) => Ok(ParsedMagnet { id, name, trackers }),
        None if v2 => Err(CoreError::UnsupportedV2Only.into()),
        None => Err(invalid("magnet", "no urn:btih info-hash")),
    }
}

pub(super) struct ParsedFile {
    pub components: Vec<String>,
    pub len: u64,
    pub padding: bool,
}

pub(super) struct ParsedTorrent {
    pub id: TorrentId,
    pub name: Option<String>,
    pub single_file: bool,
    pub files: Vec<ParsedFile>,
}

impl ParsedTorrent {
    pub fn display_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.id.to_string())
    }
}

/// Parses `.torrent` bytes with librqbit's own parser (same file names it will use).
pub(super) fn parse_torrent(bytes: &[u8]) -> Result<ParsedTorrent, EngineError> {
    if bytes.len() > MAX_TORRENT_FILE {
        return Err(invalid("torrent", "larger than 10 MiB"));
    }
    let t = librqbit::torrent_from_bytes(bytes).map_err(|e| {
        // A v2-only torrent has no v1 `pieces`; tell it apart from garbage for a better message.
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        if has(b"12:meta versioni2e") && !has(b"6:pieces") {
            CoreError::UnsupportedV2Only.into()
        } else {
            invalid("torrent", format!("not a valid torrent file: {e}"))
        }
    })?;
    let id = TorrentId::parse(&t.info_hash.as_string())?;
    let single_file = t.info.data.files.is_none();
    let info = t
        .info
        .data
        .validate()
        .map_err(|e| invalid("torrent", format!("invalid torrent info: {e}")))?;
    let files = info
        .iter_file_details()
        .map(|fd| ParsedFile {
            components: fd
                .filename
                .iter_components()
                .map(|c| c.into_owned())
                .collect(),
            len: fd.len,
            padding: fd.attrs().padding,
        })
        .collect();
    Ok(ParsedTorrent {
        id,
        name: info.name().map(|n| n.into_owned()),
        single_file,
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "d016d558f3b9944505ae2a2ea87ec12749f3add9";

    #[test]
    fn accepts_magnets_and_bare_hashes() {
        let b32 =
            data_encoding::BASE32.encode(&data_encoding::HEXLOWER.decode(HEX.as_bytes()).unwrap());
        for ok in [
            HEX.to_string(),
            HEX.to_uppercase(),
            b32.clone(),
            format!("magnet:?xt=urn:btih:{HEX}"),
            format!("MAGNET:?xt=urn:btih:{b32}&dn=x"),
            format!("  magnet:?dn=a&xt=urn:btih:{HEX}  "),
        ] {
            assert_eq!(parse_magnet(&ok).unwrap().id.as_str(), HEX, "{ok}");
        }
    }

    #[test]
    fn rejects_non_magnets() {
        for bad in [
            "",
            "http://example.com/a.torrent",
            "https://example.com/d016d558f3b9944505ae2a2ea87ec12749f3add9",
            "file:///C:/a.torrent",
            "C:\\a.torrent",
            "magnet:?dn=nohash",
            "magnet:?xt=urn:btih:zz",
            "magnet:xt=urn:btih:d016d558f3b9944505ae2a2ea87ec12749f3add9",
        ] {
            assert_eq!(
                parse_magnet(bad).unwrap_err().code(),
                "input.invalid",
                "{bad:?}"
            );
        }
    }

    #[test]
    fn v2_only_magnet_is_unsupported() {
        let m = "magnet:?xt=urn:btmh:1220caf1e1c30e81cb361b9ee167c4aa64228a7fa4fa9f6105232b28ad099f3a302e";
        assert_eq!(
            parse_magnet(m).unwrap_err().code(),
            "core.unsupported_v2_only"
        );
    }

    #[test]
    fn uri_drops_select_only_and_keeps_trackers() {
        let m = parse_magnet(&format!(
            "magnet:?xt=urn:btih:{HEX}&so=0,5-9&dn=name&tr=udp%3A%2F%2Ft.example%3A80%2Fa%3Fb%3D1%26c"
        ))
        .unwrap();
        assert_eq!(m.name.as_deref(), Some("name"));
        assert_eq!(m.trackers, ["udp://t.example:80/a?b=1&c"]);
        let uri = m.uri();
        assert!(!uri.contains("so="), "{uri}");
        // librqbit must read back the same hash and tracker.
        let back = librqbit::Magnet::parse(&uri).unwrap();
        assert_eq!(back.as_id20().unwrap().as_string(), HEX);
        assert_eq!(back.trackers, m.trackers);
        assert_eq!(back.get_select_only(), None);
    }

    #[test]
    fn torrent_garbage_and_oversize_are_invalid_input() {
        assert_eq!(
            parse_torrent(b"not bencode").err().unwrap().code(),
            "input.invalid"
        );
        let big = vec![b'd'; MAX_TORRENT_FILE + 1];
        assert_eq!(parse_torrent(&big).err().unwrap().code(), "input.invalid");
        let v2 = b"d4:infod9:file treede12:meta versioni2e4:name1:x12:piece lengthi16384eee";
        assert_eq!(
            parse_torrent(v2).err().unwrap().code(),
            "core.unsupported_v2_only"
        );
    }
}
