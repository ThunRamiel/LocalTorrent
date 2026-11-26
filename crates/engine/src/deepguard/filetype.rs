//! Real file type from magic bytes, and the extension tables the heuristics use.
//! Small own table on purpose: we only need the common types, and "unknown" is a valid answer.

use serde::{Deserialize, Serialize};

/// How many leading bytes `detect` wants (ISO9660 puts its marker at 0x8001..0x9006).
pub const SNIFF_LEN: usize = 0x9010;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Pe,
    Elf,
    Zip,
    Rar,
    SevenZip,
    Pdf,
    Matroska,
    Mp4,
    Avi,
    Wav,
    Webp,
    Mp3,
    Flac,
    Ogg,
    Jpeg,
    Png,
    Gif,
    Iso9660,
    Lnk,
    /// OLE compound file: MSI installers and legacy Office documents share this format.
    Ole,
}

impl FileKind {
    /// Extensions that legitimately carry this content.
    pub fn extensions(self) -> &'static [&'static str] {
        use FileKind::*;
        match self {
            Pe => &[
                "exe", "dll", "sys", "scr", "cpl", "ocx", "efi", "mui", "drv", "ax", "node", "pyd",
                "com", "winmd", "bin", "dat", "msstyles", "tlb",
            ],
            Elf => &["so", "bin", "elf", "o", "ko", "run", "appimage"],
            Zip => &[
                "zip", "docx", "xlsx", "pptx", "docm", "xlsm", "pptm", "jar", "apk", "epub", "odt",
                "ods", "odp", "cbz", "xpi", "nupkg", "vsix", "appx", "msix", "whl", "ipa", "kmz",
                "3mf", "aar",
            ],
            Rar => &["rar", "cbr"],
            SevenZip => &["7z", "cb7"],
            Pdf => &["pdf", "ai"],
            Matroska => &["mkv", "mka", "mks", "webm", "mk3d"],
            Mp4 => &[
                "mp4", "m4v", "m4a", "m4b", "mov", "3gp", "3g2", "heic", "heif", "avif", "f4v",
            ],
            Avi => &["avi", "divx"],
            Wav => &["wav"],
            Webp => &["webp"],
            Mp3 => &["mp3", "mp2"],
            Flac => &["flac"],
            Ogg => &["ogg", "oga", "ogv", "opus", "spx"],
            Jpeg => &["jpg", "jpeg", "jpe", "jfif"],
            Png => &["png", "apng"],
            Gif => &["gif"],
            Iso9660 => &["iso", "img"],
            Lnk => &["lnk"],
            Ole => &[
                "doc", "xls", "ppt", "msi", "msp", "mst", "msg", "pub", "vsd", "db", "dot", "xlt",
            ],
        }
    }

    pub fn is_executable(self) -> bool {
        matches!(self, FileKind::Pe | FileKind::Elf)
    }

    pub fn label(self) -> &'static str {
        use FileKind::*;
        match self {
            Pe => "Windows executable (PE)",
            Elf => "Linux executable (ELF)",
            Zip => "ZIP archive",
            Rar => "RAR archive",
            SevenZip => "7-Zip archive",
            Pdf => "PDF document",
            Matroska => "Matroska/WebM video",
            Mp4 => "MP4/QuickTime media",
            Avi => "AVI video",
            Wav => "WAV audio",
            Webp => "WebP image",
            Mp3 => "MP3 audio",
            Flac => "FLAC audio",
            Ogg => "Ogg media",
            Jpeg => "JPEG image",
            Png => "PNG image",
            Gif => "GIF image",
            Iso9660 => "ISO 9660 disc image",
            Lnk => "Windows shortcut (LNK)",
            Ole => "OLE compound file (MSI or legacy Office)",
        }
    }
}

/// Content type from the first bytes of a file. `None` means unknown, which is not a finding.
pub fn detect(b: &[u8]) -> Option<FileKind> {
    use FileKind::*;
    let at = |off: usize, sig: &[u8]| b.len() >= off + sig.len() && &b[off..off + sig.len()] == sig;
    let kind = if at(0, b"MZ") {
        Pe
    } else if at(0, b"\x7fELF") {
        Elf
    } else if at(0, b"PK\x03\x04") || at(0, b"PK\x05\x06") || at(0, b"PK\x07\x08") {
        Zip
    } else if at(0, b"Rar!\x1a\x07") {
        Rar
    } else if at(0, b"7z\xbc\xaf\x27\x1c") {
        SevenZip
    } else if at(0, b"%PDF-") {
        Pdf
    } else if at(0, b"\x1a\x45\xdf\xa3") {
        Matroska
    } else if at(4, b"ftyp") {
        Mp4
    } else if at(0, b"RIFF") && at(8, b"AVI ") {
        Avi
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        Wav
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Webp
    } else if at(0, b"ID3") || at(0, b"\xff\xfb") || at(0, b"\xff\xf3") || at(0, b"\xff\xf2") {
        Mp3
    } else if at(0, b"fLaC") {
        Flac
    } else if at(0, b"OggS") {
        Ogg
    } else if at(0, b"\xff\xd8\xff") {
        Jpeg
    } else if at(0, b"\x89PNG\r\n\x1a\n") {
        Png
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        Gif
    } else if at(0, b"L\0\0\0\x01\x14\x02\0") {
        Lnk
    } else if at(0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        Ole
    } else if at(0x8001, b"CD001") || at(0x8801, b"CD001") || at(0x9001, b"CD001") {
        Iso9660
    } else {
        return None;
    };
    Some(kind)
}

/// Lowercased last extension, if any.
pub fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// Windows runs or interprets these when opened.
pub const EXECUTABLE_EXTS: &[&str] = &[
    "exe",
    "scr",
    "com",
    "pif",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "lnk",
    "msi",
    "msp",
    "dll",
    "cpl",
    "jar",
    "reg",
    "url",
    "scf",
    "appref-ms",
    "application",
    "gadget",
    "msc",
    "inf",
    "chm",
];

pub const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "wmv", "webm", "mpg", "mpeg", "ts", "m2ts", "flv", "divx",
    "ogv", "3gp",
];
pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "flac", "m4a", "m4b", "wav", "ogg", "opus", "aac", "wma", "ape", "alac", "dsf", "mka",
];
pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff"];
pub const DOC_EXTS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "epub", "txt", "rtf",
];
/// Text-ish files with no magic bytes; any detected binary type in them is a mismatch.
pub const TEXT_EXTS: &[&str] = &[
    "txt", "nfo", "srt", "ass", "ssa", "sub", "idx", "md", "csv", "log", "cue", "m3u", "m3u8",
    "sfv", "json", "xml", "ini",
];

pub fn is_media_ext(ext: &str) -> bool {
    VIDEO_EXTS.contains(&ext) || AUDIO_EXTS.contains(&ext)
}

/// Extensions whose content we can judge. Anything else is unknown and never compared.
pub fn is_known_ext(ext: &str) -> bool {
    TEXT_EXTS.contains(&ext)
        || VIDEO_EXTS.contains(&ext)
        || AUDIO_EXTS.contains(&ext)
        || IMAGE_EXTS.contains(&ext)
        || DOC_EXTS.contains(&ext)
        || ALL_KINDS.iter().any(|k| k.extensions().contains(&ext))
}

const ALL_KINDS: &[FileKind] = {
    use FileKind::*;
    &[
        Pe, Elf, Zip, Rar, SevenZip, Pdf, Matroska, Mp4, Avi, Wav, Webp, Mp3, Flac, Ogg, Jpeg, Png,
        Gif, Iso9660, Lnk, Ole,
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_magic() {
        assert_eq!(detect(b"MZ\x90\0"), Some(FileKind::Pe));
        assert_eq!(detect(b"\x89PNG\r\n\x1a\n...."), Some(FileKind::Png));
        assert_eq!(detect(b"\0\0\0\x20ftypisom"), Some(FileKind::Mp4));
        assert_eq!(detect(b"RIFF\0\0\0\0AVI LIST"), Some(FileKind::Avi));
        assert_eq!(detect(b"\x1a\x45\xdf\xa3"), Some(FileKind::Matroska));
        let mut iso = vec![0u8; SNIFF_LEN];
        iso[0x8001..0x8006].copy_from_slice(b"CD001");
        assert_eq!(detect(&iso), Some(FileKind::Iso9660));
        assert_eq!(detect(b"hello world"), None);
        assert_eq!(detect(b""), None);
    }

    #[test]
    fn extension_parsing() {
        assert_eq!(extension("a.MP4").as_deref(), Some("mp4"));
        assert_eq!(extension(".bashrc"), None);
        assert_eq!(extension("noext"), None);
        assert!(is_known_ext("nfo") && is_known_ext("docx") && !is_known_ext("xyz123"));
    }
}
