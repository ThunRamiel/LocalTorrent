//! Layer 3: name and type heuristics. They flag tricks, they do not prove malice, so
//! nothing here is ever above `Suspicious`.

use super::{
    Finding, Layer, Severity,
    filetype::{self, FileKind},
};

fn finding(sev: Severity, id: &str, description: String, location: Option<&str>) -> Finding {
    Finding {
        layer: Layer::Heuristics,
        severity: sev,
        id: format!("heuristic.{id}"),
        description,
        location: location.map(str::to_string),
    }
}

const MEDIA_TOKENS: &[&str] = &[
    "480p",
    "576p",
    "720p",
    "1080p",
    "1080i",
    "2160p",
    "4k",
    "uhd",
    "x264",
    "x265",
    "h264",
    "h265",
    "hevc",
    "avc",
    "xvid",
    "divx",
    "bluray",
    "bdrip",
    "brrip",
    "webrip",
    "webdl",
    "hdtv",
    "dvdrip",
    "hdrip",
    "remux",
    "flac",
    "mp3",
    "320kbps",
    "aac",
    "dts",
    "ac3",
    "atmos",
    "album",
    "discography",
];

/// Torrent looks like a media release: by name tokens, or most files have a media extension.
pub fn media_like(torrent_name: &str, file_names: &[String]) -> bool {
    let lower = torrent_name.to_lowercase();
    let by_name = lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|t| MEDIA_TOKENS.contains(&t) || is_episode_tag(t));
    let media = file_names
        .iter()
        .filter(|n| filetype::extension(n).is_some_and(|e| filetype::is_media_ext(&e)))
        .count();
    by_name || (!file_names.is_empty() && media * 2 >= file_names.len() && media > 0)
}

/// `s01e02` style tag.
fn is_episode_tag(t: &str) -> bool {
    let b = t.as_bytes();
    let Some(e) = t.find('e') else { return false };
    b.first() == Some(&b's')
        && e > 1
        && e + 1 < b.len()
        && b[1..e].iter().all(u8::is_ascii_digit)
        && b[e + 1..].iter().all(u8::is_ascii_digit)
}

fn is_padding(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200b}' | '\u{2800}' | '\u{3164}')
}

const PADDING_RUN: usize = 10;

/// Findings from the name alone (works even when the content cannot be read).
pub fn name_findings(name: &str, media_like: bool, location: Option<&str>) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Some(c) = name
        .chars()
        .find(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        out.push(finding(
            Severity::Suspicious,
            "bidi_control",
            format!(
                "The name contains an invisible text-direction character (U+{:04X}). It can make a program look like another file type, e.g. a name ending in 'gpj.exe' displayed as 'exe.jpg'.",
                c as u32
            ),
            location,
        ));
    }
    let Some(ext) = filetype::extension(name) else {
        return out;
    };
    if !filetype::EXECUTABLE_EXTS.contains(&ext.as_str()) {
        return out;
    }
    let stem = &name[..name.len() - ext.len() - 1];
    if let Some(inner) = filetype::extension(stem.trim_end_matches(is_padding))
        && filetype::is_known_ext(&inner)
        && !filetype::EXECUTABLE_EXTS.contains(&inner.as_str())
    {
        out.push(finding(
            Severity::Suspicious,
            "double_extension",
            format!(
                "The name ends in '.{inner}.{ext}'. Windows can hide the last extension, so this looks like a .{inner} file but opens as a program or script."
            ),
            location,
        ));
    }
    if stem.chars().rev().take_while(|c| is_padding(*c)).count() >= PADDING_RUN {
        out.push(finding(
            Severity::Suspicious,
            "padded_extension",
            format!(
                "The name has a long run of blank characters before '.{ext}', which pushes the real extension out of view in file lists."
            ),
            location,
        ));
    }
    if media_like {
        out.push(finding(
            Severity::Suspicious,
            "executable_in_media",
            format!(
                "This torrent looks like a media release, but this file is a program or script (.{ext}). Media does not need programs to play; this is a common malware trick. If you expected software here, it may be fine."
            ),
            location,
        ));
    }
    out
}

/// Real content type versus the extension. Unknown content or unknown extensions are no finding.
pub fn type_findings(name: &str, kind: Option<FileKind>, location: Option<&str>) -> Vec<Finding> {
    let (Some(kind), Some(ext)) = (kind, filetype::extension(name)) else {
        return Vec::new();
    };
    if !filetype::is_known_ext(&ext) || kind.extensions().contains(&ext.as_str()) {
        return Vec::new();
    }
    let f = if kind.is_executable() || kind == FileKind::Lnk {
        finding(
            Severity::Suspicious,
            "disguised_executable",
            format!(
                "The content is a {}, but the name says '.{ext}'. Programs disguised as media or documents are a common malware trick.",
                kind.label()
            ),
            location,
        )
    } else {
        finding(
            Severity::Low,
            "type_mismatch",
            format!(
                "The content looks like a {}, but the extension is '.{ext}'. Usually a harmless mislabeled file, shown for information.",
                kind.label()
            ),
            location,
        )
    };
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(f: &[Finding]) -> Vec<&str> {
        f.iter().map(|f| f.id.as_str()).collect()
    }

    #[test]
    fn double_extension() {
        assert_eq!(
            ids(&name_findings("movie.mp4.exe", false, None)),
            ["heuristic.double_extension"]
        );
        assert!(name_findings("archive.tar.gz", false, None).is_empty());
        assert!(name_findings("setup.exe", false, None).is_empty());
        assert!(name_findings("v1.2.exe", false, None).is_empty());
    }

    #[test]
    fn rtl_override_name() {
        let f = name_findings("holiday\u{202e}gpj.exe", false, None);
        assert!(ids(&f).contains(&"heuristic.bidi_control"));
        assert!(f.iter().all(|f| f.severity == Severity::Suspicious));
    }

    #[test]
    fn padded_extension() {
        let name = format!("invoice.pdf{}.exe", " ".repeat(30));
        let found = name_findings(&name, false, None);
        let f = ids(&found);
        assert!(f.contains(&"heuristic.padded_extension"));
        assert!(f.contains(&"heuristic.double_extension"));
    }

    #[test]
    fn media_detection() {
        assert!(media_like("Some.Show.S01E02.1080p.WEB.x264", &[]));
        assert!(media_like("Holiday", &["a.mkv".into(), "b.txt".into()]));
        assert!(!media_like("Ubuntu 24.04 desktop", &["ubuntu.iso".into()]));
        assert!(!media_like(
            "Tools",
            &["a.exe".into(), "b.dll".into(), "c.mp3".into()]
        ));
    }

    #[test]
    fn type_vs_extension() {
        let f = type_findings("clip.mp4", Some(FileKind::Pe), None);
        assert_eq!(ids(&f), ["heuristic.disguised_executable"]);
        assert_eq!(
            ids(&type_findings("photo.jpg", Some(FileKind::Png), None)),
            ["heuristic.type_mismatch"]
        );
        assert!(type_findings("doc.docx", Some(FileKind::Zip), None).is_empty());
        assert!(type_findings("x.unknownext", Some(FileKind::Pe), None).is_empty());
        assert!(type_findings("clip.mp4", None, None).is_empty());
    }
}
