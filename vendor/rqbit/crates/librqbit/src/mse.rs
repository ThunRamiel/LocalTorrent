//! LocalTorrent: Message Stream Encryption / Protocol Encryption (MSE/PE), written from the
//! public Vuze/libtorrent specification (768-bit DH, SHA-1 key derivation, RC4-drop1024).
//!
//! Initiator A, receiver B:
//! 1. A->B: Ya, PadA
//! 2. B->A: Yb, PadB
//! 3. A->B: HASH('req1', S), HASH('req2', SKEY) xor HASH('req3', S),
//!    ENCRYPT(VC, crypto_provide, len(PadC), PadC, len(IA)), ENCRYPT(IA)
//! 4. B->A: ENCRYPT(VC, crypto_select, len(PadD), PadD), ENCRYPT2(payload)
//! 5. A->B: ENCRYPT2(payload)

use std::{
    io::{self, IoSliceMut},
    pin::Pin,
    sync::OnceLock,
    task::{Context, Poll, ready},
};

use librqbit_core::hash_id::Id20;
use num_bigint::BigUint;
use rc4::{KeyInit, StreamCipher};
use serde::{Deserialize, Serialize};
use sha1w::ISha1;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

use crate::{
    Error, Result,
    type_aliases::{BoxAsyncReadVectored, BoxAsyncWrite},
    vectored_traits::AsyncReadVectored,
};

/// Peer-wire encryption policy (outgoing and incoming).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encryption {
    /// Plain BitTorrent only (upstream behaviour).
    #[default]
    Disabled,
    /// Outgoing: try MSE (RC4 or plaintext, peer's pick), reconnect plain if it fails.
    /// Incoming: accept plain and MSE.
    Prefer,
    /// MSE with RC4 only, both directions.
    Require,
}

const P_HEX: &[u8] = b"FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A63A36210000000000090563";
const VC: [u8; 8] = [0; 8];
const CRYPTO_PLAIN: u32 = 0x01;
const CRYPTO_RC4: u32 = 0x02;
const MAX_PAD: usize = 512;
const PSTR: &[u8] = b"\x13BitTorrent protocol";

type Cipher = rc4::Rc4<rc4::consts::U20>;

fn prime() -> &'static BigUint {
    static P: OnceLock<BigUint> = OnceLock::new();
    P.get_or_init(|| BigUint::parse_bytes(P_HEX, 16).unwrap())
}

fn to96(n: &BigUint) -> [u8; 96] {
    let b = n.to_bytes_be();
    let mut out = [0u8; 96];
    out[96 - b.len()..].copy_from_slice(&b);
    out
}

fn hash(parts: &[&[u8]]) -> [u8; 20] {
    let mut h = sha1w::Sha1::new();
    for p in parts {
        h.update(p);
    }
    h.finish()
}

/// SHA1('req2', SKEY): what an incoming peer's req2^req3 must resolve to for this info hash.
pub(crate) fn req2_hash(info_hash: &Id20) -> [u8; 20] {
    hash(&[b"req2", &info_hash.0])
}

fn cipher(name: &[u8; 4], s: &[u8; 96], skey: &[u8; 20]) -> Cipher {
    let mut c = Cipher::new_from_slice(&hash(&[name, s, skey])).unwrap();
    c.apply_keystream(&mut [0u8; 1024]);
    c
}

struct Dh {
    x: BigUint,
    y: [u8; 96],
}

impl Dh {
    fn new() -> Self {
        // 160-bit private key (the spec asks for at least 128).
        Self::from_private(&rand::random::<[u8; 20]>())
    }

    fn from_private(x: &[u8]) -> Self {
        let x = BigUint::from_bytes_be(x);
        let y = to96(&BigUint::from(2u32).modpow(&x, prime()));
        Self { x, y }
    }

    fn shared(&self, other: &[u8]) -> Result<[u8; 96]> {
        let o = BigUint::from_bytes_be(other);
        let p = prime();
        if o <= BigUint::from(1u32) || o >= p - 1u32 {
            return Err(mse_err("degenerate DH public key"));
        }
        Ok(to96(&o.modpow(&self.x, p)))
    }
}

fn mse_err(msg: &'static str) -> Error {
    Error::Anyhow(anyhow::anyhow!("MSE: {msg}"))
}

fn random_pad() -> Vec<u8> {
    let n = rand::random::<u16>() as usize % (MAX_PAD + 1);
    (0..n).map(|_| rand::random::<u8>()).collect()
}

/// Buffered reads for the handshake. Holds at most what the handshake needs plus one read
/// chunk; whatever is read past the handshake is payload and goes to `MseRead`.
struct HsReader<'a> {
    r: &'a mut BoxAsyncReadVectored,
    buf: Vec<u8>,
    pos: usize,
}

impl HsReader<'_> {
    async fn fill(&mut self, n: usize) -> Result<()> {
        while self.buf.len() - self.pos < n {
            let old = self.buf.len();
            self.buf.resize(old + 1024, 0);
            let got = self.r.read(&mut self.buf[old..]).await;
            self.buf.truncate(old + *got.as_ref().unwrap_or(&0));
            match got {
                Ok(0) => return Err(mse_err("peer disconnected during handshake")),
                Ok(_) => {}
                Err(e) => return Err(Error::ReadHandshake(e)),
            }
        }
        Ok(())
    }

    async fn take(&mut self, n: usize) -> Result<&mut [u8]> {
        self.fill(n).await?;
        self.pos += n;
        Ok(&mut self.buf[self.pos - n..self.pos])
    }

    /// Skip up to `MAX_PAD` bytes until `pat` and consume it. Reads at most
    /// MAX_PAD + pat.len() (532 for req1) bytes beyond the current position.
    async fn sync(&mut self, pat: &[u8]) -> Result<()> {
        let limit = MAX_PAD + pat.len();
        loop {
            let avail = (self.buf.len() - self.pos).min(limit);
            if let Some(i) = self.buf[self.pos..self.pos + avail]
                .windows(pat.len())
                .position(|w| w == pat)
            {
                self.pos += i + pat.len();
                return Ok(());
            }
            if avail >= limit {
                return Err(mse_err("sync pattern not found"));
            }
            self.fill(avail + 1).await?;
        }
    }

    fn rest(self) -> Vec<u8> {
        self.buf[self.pos..].to_vec()
    }
}

/// Outgoing MSE handshake. `mode` is Prefer or Require. The BitTorrent handshake follows on
/// the returned streams (we send no IA).
pub(crate) async fn initiate(
    mut read: BoxAsyncReadVectored,
    mut write: BoxAsyncWrite,
    info_hash: Id20,
    mode: Encryption,
) -> Result<(BoxAsyncReadVectored, BoxAsyncWrite)> {
    let dh = Dh::new();
    let wr = |e| Error::Anyhow(anyhow::Error::new(e).context("MSE: write"));
    write
        .write_all(&[&dh.y[..], &random_pad()].concat())
        .await
        .map_err(wr)?;

    let mut hs = HsReader {
        r: &mut read,
        buf: Vec::new(),
        pos: 0,
    };
    let s = dh.shared(hs.take(96).await?)?;
    let skey = &info_hash.0;
    let mut enc = cipher(b"keyA", &s, skey);
    let mut dec = cipher(b"keyB", &s, skey);

    let provide = if mode == Encryption::Require {
        CRYPTO_RC4
    } else {
        CRYPTO_RC4 | CRYPTO_PLAIN
    };
    let mut tail = [0u8; 16];
    tail[8..12].copy_from_slice(&provide.to_be_bytes());
    // len(PadC) = 0, len(IA) = 0.
    enc.apply_keystream(&mut tail);
    let mut req23 = req2_hash(&info_hash);
    for (a, b) in req23.iter_mut().zip(hash(&[b"req3", &s])) {
        *a ^= b;
    }
    write
        .write_all(&[&hash(&[b"req1", &s])[..], &req23, &tail].concat())
        .await
        .map_err(wr)?;

    let mut vc = VC;
    cipher(b"keyB", &s, skey).apply_keystream(&mut vc);
    hs.sync(&vc).await?;
    dec.apply_keystream(&mut [0u8; 8]);
    let b = hs.take(6).await?;
    dec.apply_keystream(b);
    let select = u32::from_be_bytes(b[..4].try_into().unwrap());
    let pad_d = u16::from_be_bytes([b[4], b[5]]) as usize;
    if pad_d > MAX_PAD {
        return Err(mse_err("PadD too long"));
    }
    dec.apply_keystream(hs.take(pad_d).await?);
    let rest = hs.rest();

    match select {
        CRYPTO_RC4 => Ok(wrap(read, write, Vec::new(), rest, Some((enc, dec)))),
        CRYPTO_PLAIN if mode == Encryption::Prefer => Ok(wrap(read, write, Vec::new(), rest, None)),
        _ => Err(mse_err("peer selected an unsupported crypto method")),
    }
}

/// Incoming connection when encryption is not Disabled: a plain BitTorrent handshake or MSE.
/// `find_skey` maps SHA1('req2', SKEY) to an active info hash. Returns the info hash the
/// MSE peer asked for (None for a plain connection).
pub(crate) async fn accept(
    mut read: BoxAsyncReadVectored,
    mut write: BoxAsyncWrite,
    mode: Encryption,
    find_skey: impl Fn(&[u8; 20]) -> Option<Id20>,
) -> Result<(BoxAsyncReadVectored, BoxAsyncWrite, Option<Id20>)> {
    let mut hs = HsReader {
        r: &mut read,
        buf: Vec::new(),
        pos: 0,
    };
    hs.fill(PSTR.len()).await?;
    if hs.buf.starts_with(PSTR) {
        if mode == Encryption::Require {
            return Err(mse_err("plain connection refused, encryption is required"));
        }
        let rest = hs.rest();
        let (r, w) = wrap(read, write, Vec::new(), rest, None);
        return Ok((r, w, None));
    }

    let dh = Dh::new();
    let s = dh.shared(hs.take(96).await?)?;
    write
        .write_all(&[&dh.y[..], &random_pad()].concat())
        .await
        .map_err(|e| Error::Anyhow(anyhow::Error::new(e).context("MSE: write")))?;

    hs.sync(&hash(&[b"req1", &s])).await?;
    let mut target: [u8; 20] = hs.take(20).await?.try_into().unwrap();
    for (a, b) in target.iter_mut().zip(hash(&[b"req3", &s])) {
        *a ^= b;
    }
    let info_hash = find_skey(&target).ok_or_else(|| mse_err("no torrent matches SKEY"))?;
    let skey = &info_hash.0;
    let mut dec = cipher(b"keyA", &s, skey);
    let mut enc = cipher(b"keyB", &s, skey);

    let b = hs.take(14).await?;
    dec.apply_keystream(b);
    if b[..8] != VC {
        return Err(mse_err("bad VC"));
    }
    let provide = u32::from_be_bytes(b[8..12].try_into().unwrap());
    let pad_c = u16::from_be_bytes([b[12], b[13]]) as usize;
    if pad_c > MAX_PAD {
        return Err(mse_err("PadC too long"));
    }
    dec.apply_keystream(hs.take(pad_c).await?);
    let b = hs.take(2).await?;
    dec.apply_keystream(b);
    let ia_len = u16::from_be_bytes([b[0], b[1]]) as usize;
    let mut ia = hs.take(ia_len).await?.to_vec();
    dec.apply_keystream(&mut ia);

    let select = if provide & CRYPTO_RC4 != 0 {
        CRYPTO_RC4
    } else if provide & CRYPTO_PLAIN != 0 && mode == Encryption::Prefer {
        CRYPTO_PLAIN
    } else {
        return Err(mse_err("no acceptable crypto method offered"));
    };
    let mut reply = [0u8; 14];
    reply[8..12].copy_from_slice(&select.to_be_bytes());
    enc.apply_keystream(&mut reply);
    write
        .write_all(&reply)
        .await
        .map_err(|e| Error::Anyhow(anyhow::Error::new(e).context("MSE: write")))?;

    let rest = hs.rest();
    let ciphers = (select == CRYPTO_RC4).then_some((enc, dec));
    let (r, w) = wrap(read, write, ia, rest, ciphers);
    Ok((r, w, Some(info_hash)))
}

/// `ia`: decrypted initial payload. `rest`: raw bytes already read past the handshake
/// (decrypted here when RC4 is on). Both are served before the socket.
fn wrap(
    read: BoxAsyncReadVectored,
    write: BoxAsyncWrite,
    mut prefix: Vec<u8>,
    mut rest: Vec<u8>,
    ciphers: Option<(Cipher, Cipher)>,
) -> (BoxAsyncReadVectored, BoxAsyncWrite) {
    let (write, cipher): (BoxAsyncWrite, _) = match ciphers {
        Some((enc, mut dec)) => {
            dec.apply_keystream(&mut rest);
            (Box::new(MseWrite::new(write, enc)), Some(dec))
        }
        None => (write, None),
    };
    prefix.extend_from_slice(&rest);
    if prefix.is_empty() && cipher.is_none() {
        return (read, write);
    }
    let read = Box::new(MseRead {
        inner: read,
        prefix,
        pos: 0,
        cipher,
    });
    (read, write)
}

/// Serves already-read plaintext first, then decrypts the stream (if `cipher`).
struct MseRead {
    inner: BoxAsyncReadVectored,
    prefix: Vec<u8>,
    pos: usize,
    cipher: Option<Cipher>,
}

impl MseRead {
    fn take_prefix(&mut self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.prefix.len() - self.pos);
        out[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
        self.pos += n;
        if self.pos == self.prefix.len() {
            self.prefix = Vec::new();
            self.pos = 0;
        }
        n
    }
}

impl AsyncRead for MseRead {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.prefix.is_empty() {
            let n = this.take_prefix(buf.initialize_unfilled());
            buf.advance(n);
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        if let Some(c) = this.cipher.as_mut() {
            c.apply_keystream(&mut buf.filled_mut()[before..]);
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncReadVectored for MseRead {
    fn poll_read_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        vec: &mut [IoSliceMut<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.prefix.is_empty() && this.cipher.is_none() {
            return Pin::new(&mut this.inner).poll_read_vectored(cx, vec);
        }
        // Non-vectored when decrypting: the uTP reader advances the caller's IoSliceMuts in
        // place, so the bytes it wrote could not be found again for decryption.
        let Some(first) = vec.iter_mut().find(|s| !s.is_empty()) else {
            return Poll::Ready(Ok(0));
        };
        let mut rb = ReadBuf::new(first);
        ready!(Pin::new(this).poll_read(cx, &mut rb))?;
        Poll::Ready(Ok(rb.filled().len()))
    }
}

/// RC4-encrypting writer. A chunk is reported written only once all of its ciphertext is
/// on the wire, so a caller retrying after Pending (as `write_all` does) sees normal
/// semantics. shortcut: a caller that abandons a pending write and writes different data
/// would desync the stream; peer_connection only drops the connection in that case.
struct MseWrite {
    inner: BoxAsyncWrite,
    cipher: Cipher,
    buf: Vec<u8>,
    written: usize,
    accepted: usize,
}

impl MseWrite {
    fn new(inner: BoxAsyncWrite, cipher: Cipher) -> Self {
        Self {
            inner,
            cipher,
            buf: Vec::new(),
            written: 0,
            accepted: 0,
        }
    }

    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.written < self.buf.len() {
            let n = ready!(Pin::new(&mut self.inner).poll_write(cx, &self.buf[self.written..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.written += n;
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for MseWrite {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.buf.is_empty() {
            let n = data.len().min(16 * 1024);
            this.buf.extend_from_slice(&data[..n]);
            this.cipher.apply_keystream(&mut this.buf);
            this.accepted = n;
            this.written = 0;
        }
        ready!(this.poll_drain(cx))?;
        this.buf.clear();
        Poll::Ready(Ok(this.accepted))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // The drained chunk stays in `buf` until poll_write reports it.
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vectored_traits::AsyncReadVectoredIntoCompat;

    fn pipe() -> (
        (BoxAsyncReadVectored, BoxAsyncWrite),
        (BoxAsyncReadVectored, BoxAsyncWrite),
    ) {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        (
            (Box::new(ar.into_vectored_compat()), Box::new(aw)),
            (Box::new(br.into_vectored_compat()), Box::new(bw)),
        )
    }

    #[test]
    fn rc4_known_vectors() {
        // RFC 6229, 40-bit key 0x0102030405, keystream at offsets 0 and 1024 (drop1024).
        let mut c = rc4::Rc4::<rc4::consts::U5>::new_from_slice(&[1, 2, 3, 4, 5]).unwrap();
        let mut ks = [0u8; 1040];
        c.apply_keystream(&mut ks);
        assert_eq!(hex::encode(&ks[..16]), "b2396305f03dc027ccc3524a0a1118a8");
        assert_eq!(hex::encode(&ks[1024..]), "30abbcc7c20b01609f23ee2d5f6bb7df");
    }

    #[test]
    fn dh_and_key_derivation_known_vectors() {
        // Vectors computed independently (Node BigInt modpow + a hand-written RC4, outside
        // this crate): Xa = 0x01..0x14, Xb = 0x65..0x78, SKEY = 20 x 0x07.
        let xa: Vec<u8> = (1..=20).collect();
        let xb: Vec<u8> = (101..=120).collect();
        let (a, b) = (Dh::from_private(&xa), Dh::from_private(&xb));
        assert_eq!(
            hex::encode(a.y),
            "96e112dab29e8c5272accb9b17b26887ce54a144a4e3b697c7d159b7a817e556b0918db2b4c658e02a87f7e5fb14b18a553e084cbf3dad2d30f16596ccb982d406258c61b30c5c1dae2ddc60bdbd48d79896312aad63238c39e1a633821eb693"
        );
        let s = a.shared(&b.y).unwrap();
        assert_eq!(s, b.shared(&a.y).unwrap());
        assert_eq!(
            hex::encode(s),
            "d05ed96a95215a89b44073afe5d0b1626289ac01cff7849392948b2470b346547e944d7562a897ae86976bc389999083ec09572dbdc8ed7f6a0a86a1aa42a3ca04209b72d8239890360435640643b76479ed7836f1857963fcc7cb72084c3ab4"
        );
        let skey = [7u8; 20];
        assert_eq!(
            hex::encode(hash(&[b"req1", &s])),
            "78fffb0f23055a793ff7609f359e04e383ec3505"
        );
        let mut req23 = req2_hash(&Id20::new(skey));
        for (x, y) in req23.iter_mut().zip(hash(&[b"req3", &s])) {
            *x ^= y;
        }
        assert_eq!(
            hex::encode(req23),
            "71d78150e85448ce01f25cccacd68f4ff1fe589f"
        );
        let mut vc = VC;
        cipher(b"keyA", &s, &skey).apply_keystream(&mut vc);
        assert_eq!(hex::encode(vc), "6001a24df82bedd6");
        let mut vc = VC;
        cipher(b"keyB", &s, &skey).apply_keystream(&mut vc);
        assert_eq!(hex::encode(vc), "1f1175239bd82cb0");
        // Degenerate public keys are refused.
        assert!(a.shared(&[0u8; 96]).is_err());
        assert!(a.shared(&to96(&BigUint::from(1u32))).is_err());
        assert!(a.shared(&to96(&(prime() - 1u32))).is_err());
    }

    async fn roundtrip(init_mode: Encryption, acc_mode: Encryption) -> Result<()> {
        let ih = Id20::new([7u8; 20]);
        let ((ar, aw), (br, bw)) = pipe();
        let a = initiate(ar, aw, ih, init_mode);
        let b = accept(br, bw, acc_mode, |h| (*h == req2_hash(&ih)).then_some(ih));
        let (a, b) = tokio::join!(a, b);
        let (mut ar, mut aw) = a?;
        let (mut br, mut bw, got) = b?;
        assert_eq!(got, Some(ih));
        let big: Vec<u8> = (0..100_000u32).map(|i| i.to_le_bytes()[0]).collect();
        let (w, r) = tokio::join!(aw.write_all(&big), async {
            let mut v = vec![0u8; big.len()];
            br.read_exact(&mut v).await.map(|_| v)
        });
        w.unwrap();
        assert_eq!(r.unwrap(), big);
        bw.write_all(b"pong").await.unwrap();
        let mut p = [0u8; 4];
        ar.read_exact(&mut p).await.unwrap();
        assert_eq!(&p, b"pong");
        Ok(())
    }

    #[tokio::test]
    async fn handshake_modes() {
        roundtrip(Encryption::Prefer, Encryption::Prefer)
            .await
            .unwrap();
        roundtrip(Encryption::Require, Encryption::Require)
            .await
            .unwrap();
        roundtrip(Encryption::Require, Encryption::Prefer)
            .await
            .unwrap();
        roundtrip(Encryption::Prefer, Encryption::Require)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn wrong_skey_is_rejected() {
        let ((ar, aw), (br, bw)) = pipe();
        let a = initiate(ar, aw, Id20::new([1u8; 20]), Encryption::Prefer);
        let other = Id20::new([2u8; 20]);
        let b = accept(br, bw, Encryption::Prefer, |h| {
            (*h == req2_hash(&other)).then_some(other)
        });
        let (a, b) = tokio::join!(a, b);
        assert!(b.err().unwrap().to_string().contains("SKEY"));
        assert!(a.is_err());
    }

    #[tokio::test]
    async fn plain_detected_and_require_refuses_plain() {
        let mut hs = PSTR.to_vec();
        hs.extend_from_slice(&[0u8; 48]);
        for mode in [Encryption::Prefer, Encryption::Require] {
            let ((_ar, mut aw), (br, bw)) = pipe();
            aw.write_all(&hs).await.unwrap();
            let res = accept(br, bw, mode, |_| None).await;
            match mode {
                Encryption::Require => assert!(res.is_err()),
                _ => {
                    let (mut r, _, ih) = res.unwrap();
                    assert_eq!(ih, None);
                    let mut got = vec![0u8; hs.len()];
                    r.read_exact(&mut got).await.unwrap();
                    assert_eq!(got, hs);
                }
            }
        }
    }

    #[tokio::test]
    async fn garbage_is_rejected_with_bounded_reads() {
        // A peer streaming endless garbage: accept must fail after the 532-byte req1 window,
        // never panic or buffer unboundedly.
        for seed in 0..32u8 {
            let ((_ar, mut aw), (br, bw)) = pipe();
            let feeder = tokio::spawn(async move {
                let chunk: Vec<u8> = (0..4096u32)
                    .map(|i| i.to_le_bytes()[0] ^ seed ^ 0x5a)
                    .collect();
                for _ in 0..64 {
                    if aw.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
            });
            let res = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                accept(br, bw, Encryption::Prefer, |_| None),
            )
            .await
            .expect("accept hung on garbage");
            assert!(res.is_err());
            feeder.abort();
        }
        // Short garbage then EOF.
        for len in [0usize, 1, 19, 20, 95, 96, 200, 700] {
            let ((ar, mut aw), (br, bw)) = pipe();
            aw.write_all(&vec![0xAB; len]).await.unwrap();
            drop((ar, aw)); // EOF needs both halves gone
            assert!(accept(br, bw, Encryption::Prefer, |_| None).await.is_err());
        }
    }
}
