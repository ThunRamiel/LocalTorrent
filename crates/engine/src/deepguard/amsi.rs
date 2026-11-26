//! Antivirus layer via AMSI (Windows Antimalware Scan Interface). AMSI is the documented way
//! for an application to hand content to whatever antivirus is registered as provider
//! (Defender, Norton, ESET, ...). We only ask; nothing is configured, disabled or bypassed.
//!
//! The unsafe FFI is confined to this file: RAII wrappers for the context, session and
//! registry key, each with a SAFETY note.

use std::ffi::c_void;

use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::{
        Antimalware::{
            AMSI_RESULT, AMSI_RESULT_BLOCKED_BY_ADMIN_END, AMSI_RESULT_BLOCKED_BY_ADMIN_START,
            AMSI_RESULT_DETECTED, AmsiCloseSession, AmsiInitialize, AmsiOpenSession,
            AmsiScanBuffer, AmsiUninitialize, HAMSICONTEXT, HAMSISESSION,
        },
        Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
            RegGetValueW, RegOpenKeyExW,
        },
    },
};

/// Buffer size per `AmsiScanBuffer` call. Files up to this size reach the provider whole
/// (full format context); bigger ranges are split with `CHUNK_OVERLAP` so a signature on a
/// boundary is still seen in one piece.
pub const CHUNK: usize = 16 << 20;
pub const CHUNK_OVERLAP: usize = 64 << 10;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn hr_err(call: &str, hr: i32) -> String {
    format!("{call} failed with HRESULT 0x{:08X}", hr as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmsiVerdict {
    /// AMSI_RESULT_CLEAN or NOT_DETECTED. The provider did not object; not a "safe" claim.
    NotDetected(AMSI_RESULT),
    /// `AmsiResultIsMalware`: result >= AMSI_RESULT_DETECTED.
    Detected(AMSI_RESULT),
    /// Admin policy blocked the content (0x4000..=0x4FFF); the provider gave no verdict.
    BlockedByAdmin(AMSI_RESULT),
}

pub fn classify(r: AMSI_RESULT) -> AmsiVerdict {
    if r >= AMSI_RESULT_DETECTED {
        AmsiVerdict::Detected(r)
    } else if (AMSI_RESULT_BLOCKED_BY_ADMIN_START..=AMSI_RESULT_BLOCKED_BY_ADMIN_END).contains(&r) {
        AmsiVerdict::BlockedByAdmin(r)
    } else {
        AmsiVerdict::NotDetected(r)
    }
}

/// Display names of the registered AMSI providers (`HKLM\SOFTWARE\Microsoft\AMSI\Providers`,
/// name from the CLSID default value, else the CLSID). Empty: no provider, AMSI is useless.
pub fn providers() -> Vec<String> {
    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: key was opened by RegOpenKeyExW below and is closed exactly once.
            unsafe { RegCloseKey(self.0) };
        }
    }
    let path = wide(r"SOFTWARE\Microsoft\AMSI\Providers");
    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: `path` is NUL-terminated; `hkey` is a valid out pointer. Read-only access.
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut hkey) }
        != ERROR_SUCCESS
    {
        return Vec::new();
    }
    let key = Key(hkey);
    let mut out = Vec::new();
    for i in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: `name`/`len` describe a writable buffer; optional out params are null.
        let rc = unsafe {
            RegEnumKeyExW(
                key.0,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            break; // ERROR_NO_MORE_ITEMS, or an error: either way stop listing
        }
        let clsid = String::from_utf16_lossy(&name[..len as usize]);
        out.push(clsid_name(&clsid).unwrap_or(clsid));
    }
    out
}

fn clsid_name(clsid: &str) -> Option<String> {
    let sub = wide(&format!(r"SOFTWARE\Classes\CLSID\{clsid}"));
    let mut buf = [0u16; 512];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `sub` is NUL-terminated; null value name = default value; `buf`/`bytes`
    // describe a writable buffer and RRF_RT_REG_SZ guarantees NUL-terminated text.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            sub.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut bytes,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let n = (bytes as usize / 2).saturating_sub(1); // drop the terminating NUL
    Some(String::from_utf16_lossy(&buf[..n.min(buf.len())])).filter(|s| !s.is_empty())
}

/// One AMSI context (`AmsiInitialize`). Created per scan run; deliberately not `Send`/`Sync`.
pub struct Amsi {
    ctx: HAMSICONTEXT,
}

impl Amsi {
    pub fn new() -> Result<Self, String> {
        let app = wide("LocalTorrent");
        let mut ctx: HAMSICONTEXT = std::ptr::null_mut();
        // SAFETY: `app` is NUL-terminated and outlives the call; `ctx` is a valid out pointer.
        let hr = unsafe { AmsiInitialize(app.as_ptr(), &mut ctx) };
        if hr < 0 || ctx.is_null() {
            return Err(hr_err("AmsiInitialize", hr));
        }
        Ok(Self { ctx })
    }

    /// A session groups the chunks of one file so the provider can correlate them.
    pub fn session(&self) -> Result<Session<'_>, String> {
        let mut s: HAMSISESSION = std::ptr::null_mut();
        // SAFETY: `self.ctx` is a live context; `s` is a valid out pointer.
        let hr = unsafe { AmsiOpenSession(self.ctx, &mut s) };
        if hr < 0 {
            return Err(hr_err("AmsiOpenSession", hr));
        }
        Ok(Session { amsi: self, s })
    }
}

impl Drop for Amsi {
    fn drop(&mut self) {
        // SAFETY: context came from AmsiInitialize; sessions borrow `self`, so all are closed.
        unsafe { AmsiUninitialize(self.ctx) }
    }
}

pub struct Session<'a> {
    amsi: &'a Amsi,
    s: HAMSISESSION,
}

impl Session<'_> {
    /// Scans one buffer (must be < 4 GiB). `name` is shown by the provider (we pass the path).
    pub fn scan(&self, data: &[u8], name: &str) -> Result<AmsiVerdict, String> {
        let len = u32::try_from(data.len()).map_err(|_| "AMSI buffer too large".to_string())?;
        let name = wide(name);
        let mut result: AMSI_RESULT = 0;
        // SAFETY: buffer/len describe `data`; `name` is NUL-terminated; all outlive the call.
        let hr = unsafe {
            AmsiScanBuffer(
                self.amsi.ctx,
                data.as_ptr() as *const c_void,
                len,
                name.as_ptr(),
                self.s,
                &mut result,
            )
        };
        if hr < 0 {
            return Err(hr_err("AmsiScanBuffer", hr));
        }
        Ok(classify(result))
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // SAFETY: session opened on this live context and closed exactly once.
        unsafe { AmsiCloseSession(self.amsi.ctx, self.s) }
    }
}

/// Feeds `data` to `scan` in `chunk`-sized, `overlap`-overlapping pieces. Stops at the first
/// detection; a block-by-admin result is remembered but scanning continues.
pub fn scan_chunked(
    data: &[u8],
    chunk: usize,
    overlap: usize,
    mut scan: impl FnMut(&[u8]) -> Result<AmsiVerdict, String>,
) -> Result<AmsiVerdict, String> {
    assert!(chunk > overlap);
    let mut verdict = AmsiVerdict::NotDetected(0);
    let mut start = 0;
    loop {
        let end = (start + chunk).min(data.len());
        match scan(&data[start..end])? {
            v @ AmsiVerdict::Detected(_) => return Ok(v),
            v @ AmsiVerdict::BlockedByAdmin(_) => verdict = v,
            AmsiVerdict::NotDetected(_) => {}
        }
        if end == data.len() {
            return Ok(verdict);
        }
        start = end - overlap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        assert_eq!(classify(0), AmsiVerdict::NotDetected(0));
        assert_eq!(classify(1), AmsiVerdict::NotDetected(1));
        assert_eq!(classify(16384), AmsiVerdict::BlockedByAdmin(16384));
        assert_eq!(classify(20479), AmsiVerdict::BlockedByAdmin(20479));
        assert_eq!(classify(32768), AmsiVerdict::Detected(32768));
        assert_eq!(classify(40000), AmsiVerdict::Detected(40000));
    }

    #[test]
    fn chunking_covers_everything_with_overlap() {
        let data: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let mut pieces = Vec::new();
        let v = scan_chunked(&data, 4096, 100, |c| {
            pieces.push(c.len());
            Ok(AmsiVerdict::NotDetected(1))
        })
        .unwrap();
        assert_eq!(v, AmsiVerdict::NotDetected(0));
        assert_eq!(pieces, [4096, 4096, 2008]); // 0..4096, 3996..8092, 7992..10000
        // Empty input is still one (empty) scan, so the provider sees the file.
        let mut n = 0;
        scan_chunked(&[], 4096, 100, |_| {
            n += 1;
            Ok(AmsiVerdict::NotDetected(1))
        })
        .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn chunking_stops_on_detection_and_keeps_admin_block() {
        let data = vec![0u8; 10_000];
        let mut calls = 0;
        let v = scan_chunked(&data, 4096, 100, |_| {
            calls += 1;
            Ok(if calls == 2 {
                AmsiVerdict::Detected(32768)
            } else {
                AmsiVerdict::NotDetected(1)
            })
        });
        assert_eq!((v.unwrap(), calls), (AmsiVerdict::Detected(32768), 2));
        let v = scan_chunked(&data, 4096, 100, |_| Ok(AmsiVerdict::BlockedByAdmin(16384)));
        assert_eq!(v.unwrap(), AmsiVerdict::BlockedByAdmin(16384));
    }

    /// Feasibility probe: in-memory buffers only, nothing written to disk. The EICAR part runs
    /// only with LT_AV_TESTS=1 (see `crate::deepguard::tests::av_tests_enabled`).
    #[test]
    fn probe_provider() {
        println!("AMSI providers: {:?}", providers());
        let amsi = match Amsi::new() {
            Ok(a) => a,
            Err(e) => {
                println!("AMSI probe: unavailable: {e}");
                return;
            }
        };
        let s = amsi.session().unwrap();
        let benign = s.scan(
            b"Plain release notes, nothing to see.",
            "LocalTorrent-amsi-probe-benign",
        );
        println!("AMSI probe: benign={benign:?}");
        assert!(
            matches!(benign, Ok(AmsiVerdict::NotDetected(_))),
            "{benign:?}"
        );
        if crate::deepguard::tests::av_tests_enabled() {
            let eicar = s.scan(
                &crate::deepguard::tests::eicar(),
                "LocalTorrent-amsi-probe-eicar",
            );
            println!("AMSI probe: eicar={eicar:?}");
        }
    }
}
