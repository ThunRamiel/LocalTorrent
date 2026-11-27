use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, bail};
use librqbit_dualstack_sockets::ConnectOpts;
use librqbit_utp::{BindDevice, UtpSocketUdp};
use serde::Serialize;
use tracing::debug;

use crate::{
    Error, PeerConnectionOptions, Result,
    type_aliases::{BoxAsyncReadVectored, BoxAsyncWrite},
    vectored_traits::AsyncReadVectoredIntoCompat,
};

#[derive(Debug, Clone, Copy, Serialize)]
pub enum ConnectionKind {
    #[serde(rename = "tcp")]
    Tcp,
    #[serde(rename = "utp")]
    Utp,
    #[serde(rename = "socks")]
    Socks,
}

impl std::fmt::Display for ConnectionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectionKind::Tcp => f.write_str("tcp"),
            ConnectionKind::Utp => f.write_str("uTP"),
            ConnectionKind::Socks => f.write_str("socks"),
        }
    }
}

pub struct ConnectionOptions {
    // socks5://[username:password@]host:port
    // If set, all outgoing connections will go through the proxy over TCP.
    pub proxy_url: Option<String>,
    // TCP outgoing connections are enabled by default
    pub enable_tcp: bool,
    pub peer_opts: Option<PeerConnectionOptions>,
}

impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            enable_tcp: true,
            proxy_url: None,
            peer_opts: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SocksProxyConfig {
    pub host: String,
    pub port: u16,
    pub username_password: Option<(String, String)>,
}

#[derive(Default, Debug, Clone)]
pub(crate) struct StreamConnectorArgs {
    pub enable_tcp: bool,
    pub socks_proxy_config: Option<SocksProxyConfig>,
    pub utp_socket: Option<Arc<UtpSocketUdp>>,
    pub bind_device: Option<BindDevice>,
    pub bind_ip: Option<IpAddr>,
    pub ipv4_only: bool,
}

impl SocksProxyConfig {
    /// socks5h:// resolves hostnames via the proxy; socks5:// resolves them locally.
    pub fn parse(url: &str) -> anyhow::Result<Self> {
        let url = ::url::Url::parse(url).context("invalid proxy URL")?;
        match url.scheme() {
            "socks5" | "socks5h" => {}
            other => anyhow::bail!("unsupported proxy URL scheme \"{other}\""),
        }
        let host = url.host_str().context("missing host")?;
        let port = url.port().context("missing port")?;
        let up = url
            .password()
            .map(|p| (url.username().to_owned(), p.to_owned()));
        Ok(Self {
            host: host.to_owned(),
            port,
            username_password: up,
        })
    }

    async fn connect(
        &self,
        addr: SocketAddr,
    ) -> tokio_socks::Result<(
        impl tokio::io::AsyncRead + Unpin + 'static,
        impl tokio::io::AsyncWrite + Unpin + 'static,
    )> {
        let proxy_addr = (self.host.as_str(), self.port);

        let stream = if let Some((username, password)) = self.username_password.as_ref() {
            tokio_socks::tcp::Socks5Stream::connect_with_password(
                proxy_addr,
                addr,
                username.as_str(),
                password.as_str(),
            )
            .await?
        } else {
            tokio_socks::tcp::Socks5Stream::connect(proxy_addr, addr).await?
        };

        Ok(tokio::io::split(stream))
    }
}

gen_stats!(SingleStatAtomic SingleStatSnapshot, [
    attempts u64,
    successes u64,
    errors u64
], []);
gen_stats!(PerFamilyAtomic PerFamilySnapshot, [], [
    v4 SingleStatAtomic SingleStatSnapshot,
    v6 SingleStatAtomic SingleStatSnapshot
]);
gen_stats!(ConnectStatsAtomic ConnectStatsSnapshot, [], [
    socks PerFamilyAtomic PerFamilySnapshot,
    tcp PerFamilyAtomic PerFamilySnapshot,
    utp PerFamilyAtomic PerFamilySnapshot
]);

#[derive(Debug)]
pub(crate) struct StreamConnector {
    proxy_config: Option<SocksProxyConfig>,
    enable_tcp: bool,
    bind_device: Option<BindDevice>,
    bind_ip: Option<IpAddr>,
    utp_socket: Option<Arc<librqbit_utp::UtpSocketUdp>>,
    stats: ConnectStatsAtomic,
    ipv4_only: bool,
    /// LocalTorrent: peers whose last TCP connection closed before sending a byte. libtorrent
    /// with TCP disabled (qBittorrent "uTP only") still accepts TCP and closes it at once, so
    /// TCP always won the race and uTP was never tried. The next connect to them starts with uTP.
    tcp_rejected: TcpRejected,
}

type TcpRejected = Arc<parking_lot::Mutex<std::collections::HashSet<SocketAddr>>>;

impl StreamConnector {
    pub async fn new(config: StreamConnectorArgs) -> anyhow::Result<Self> {
        #[allow(clippy::single_match)]
        match (
            config.socks_proxy_config.is_some(),
            config.enable_tcp,
            config.utp_socket.is_some(),
        ) {
            (false, false, false) => {
                bail!("no way to connect to peers, enable TCP, uTP or socks proxy")
            }
            _ => {
                // TODO: maybe validate other combinations. For now there's no way to disable TCP
            }
        }

        Ok(Self {
            proxy_config: config.socks_proxy_config,
            enable_tcp: config.enable_tcp,
            utp_socket: config.utp_socket,
            bind_device: config.bind_device,
            bind_ip: config.bind_ip,
            stats: Default::default(),
            ipv4_only: config.ipv4_only,
            tcp_rejected: Default::default(),
        })
    }

    fn get_stat(&self, kind: ConnectionKind, is_v6: bool) -> &SingleStatAtomic {
        let stat = match kind {
            ConnectionKind::Tcp => &self.stats.tcp,
            ConnectionKind::Utp => &self.stats.utp,
            ConnectionKind::Socks => &self.stats.socks,
        };
        if is_v6 { &stat.v6 } else { &stat.v4 }
    }

    async fn with_stat<R, E>(
        &self,
        kind: ConnectionKind,
        is_v6: bool,
        fut: impl Future<Output = std::result::Result<R, E>>,
    ) -> std::result::Result<R, E> {
        let stat = self.get_stat(kind, is_v6);
        stat.attempts(1);
        fut.await
            .inspect(|_| stat.successes(1))
            .inspect_err(|_| stat.errors(1))
    }

    async fn tcp_connect(
        &self,
        addr: SocketAddr,
    ) -> librqbit_dualstack_sockets::Result<tokio::net::TcpStream> {
        if let Some(ip) = self.bind_ip {
            return self
                .with_stat(
                    ConnectionKind::Tcp,
                    addr.is_ipv6(),
                    tcp_connect_from(ip, addr),
                )
                .await;
        }
        self.with_stat(
            ConnectionKind::Tcp,
            addr.is_ipv6(),
            librqbit_dualstack_sockets::tcp_connect(
                addr,
                ConnectOpts {
                    // Setting source port doesn't work with cloudflare warp on linux
                    // source_port: self.tcp_source_port,
                    source_port: None,
                    bind_device: self.bind_device.as_ref(),
                },
            ),
        )
        .await
    }

    pub fn stats(&self) -> &ConnectStatsAtomic {
        &self.stats
    }

    pub async fn connect(
        &self,
        addr: SocketAddr,
    ) -> Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)> {
        if addr.port() == 0 {
            return Err(Error::Anyhow(anyhow::anyhow!(
                "invalid peer address (port 0): {}",
                addr
            )));
        }

        if self.ipv4_only && addr.is_ipv6() {
            return Err(Error::Anyhow(anyhow::anyhow!(
                "ipv6 disabled, skipping connection to {}",
                addr
            )));
        }

        if let Some(proxy) = self.proxy_config.as_ref() {
            let (r, w) = self
                .with_stat(ConnectionKind::Socks, addr.is_ipv6(), proxy.connect(addr))
                .await?;
            debug!(?addr, "connected through SOCKS5");
            return Ok((
                ConnectionKind::Socks,
                Box::new(r.into_vectored_compat()),
                Box::new(w),
            ));
        }

        // Try to connect over TCP first. If in 1 second we haven't connected, try uTP also (if configured).
        // Whoever connects first wins. LocalTorrent: uTP goes first (TCP after 1 s or a uTP
        // failure) for a peer that closed our last TCP connection without sending anything.
        let utp_first =
            self.enable_tcp && self.utp_socket.is_some() && self.tcp_rejected.lock().remove(&addr);
        let utp_failed_notify = tokio::sync::Notify::new();
        let tcp_connect = async {
            if !self.enable_tcp {
                return Ok(None);
            }
            if utp_first {
                tokio::select! {
                    _ = utp_failed_notify.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
            let conn = self.tcp_connect(addr).await?;
            debug!(?addr, "connected over TCP");
            Ok::<_, librqbit_dualstack_sockets::Error>(Some(conn))
        };

        let tcp_failed_notify = tokio::sync::Notify::new();

        let utp_connect = async {
            let sock = match self.utp_socket.as_ref() {
                Some(sock) => sock,
                None => return Ok(None),
            };

            // Give TCP priority as it's more mature and simpler.
            if self.enable_tcp && !utp_first {
                // wait until either 1 second has passed or TCP failed.
                tokio::select! {
                    _ = tcp_failed_notify.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }

            let conn = self
                .with_stat(ConnectionKind::Utp, addr.is_ipv6(), sock.connect(addr))
                .await?;

            debug!(?addr, "connected over uTP");
            Ok(Some(conn))
        };

        tokio::pin!(tcp_connect);
        tokio::pin!(utp_connect);

        let mut tcp_err: Option<Option<librqbit_dualstack_sockets::Error>> = None;
        let mut utp_err: Option<Option<librqbit_utp::Error>> = None;

        // wait until all fail, or one succeeds.
        loop {
            if let (Some(tcp), Some(utp)) = (tcp_err.as_mut(), utp_err.as_mut()) {
                match (tcp.take(), utp.take()) {
                    (Some(tcp), Some(utp)) => return Err(Error::Connect { tcp, utp }),
                    (Some(tcp), None) => return Err(Error::TcpConnect(tcp)),
                    (None, Some(utp)) => return Err(Error::UtpConnect(utp)),
                    (None, None) => return Err(Error::ConnectDisabled),
                }
            }
            tokio::select! {
                tcp_res = &mut tcp_connect, if tcp_err.is_none() => {
                    match tcp_res {
                        Ok(Some(stream)) => {
                            let (r, w) = stream.into_split();
                            let r = TcpReadHalf {
                                inner: r,
                                rejected: Some((self.tcp_rejected.clone(), addr)),
                            };
                            return Ok((ConnectionKind::Tcp, Box::new(r), Box::new(w)));
                        },
                        Ok(None) => {
                            tcp_err = Some(None);
                            tcp_failed_notify.notify_waiters();
                        }
                        Err(e) => {
                            tcp_err = Some(Some(e));
                            tcp_failed_notify.notify_waiters();
                        }
                    }
                },
                utp_res = &mut utp_connect, if utp_err.is_none() => {
                    match utp_res {
                        Ok(Some(stream)) => {
                            let (r, w) = stream.split();
                            return Ok((ConnectionKind::Utp, Box::new(r), Box::new(w)));
                        },
                        Ok(None) => {
                            utp_err = Some(None);
                            utp_failed_notify.notify_waiters();
                        }
                        Err(e) => {
                            utp_err = Some(Some(e));
                            utp_failed_notify.notify_waiters();
                        }
                    }
                },
            };
        }
    }
}

/// LocalTorrent: TCP read half that, if dropped before any byte arrived, records the peer in
/// `StreamConnector::tcp_rejected`.
struct TcpReadHalf {
    inner: tokio::net::tcp::OwnedReadHalf,
    rejected: Option<(TcpRejected, SocketAddr)>,
}

impl TcpReadHalf {
    fn on_read<T>(&mut self, res: &std::io::Result<T>, n: usize) {
        if res.is_ok() && n > 0 {
            self.rejected = None;
        }
    }
}

impl Drop for TcpReadHalf {
    fn drop(&mut self) {
        if let Some((set, addr)) = self.rejected.take() {
            let mut set = set.lock();
            // shortcut: bounded by clearing; marks are lost when > 4096 peers reject TCP at once.
            if set.len() >= 4096 {
                set.clear();
            }
            set.insert(addr);
        }
    }
}

impl tokio::io::AsyncRead for TcpReadHalf {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let res = std::task::ready!(std::pin::Pin::new(&mut this.inner).poll_read(cx, buf));
        this.on_read(&res, buf.filled().len() - before);
        std::task::Poll::Ready(res)
    }
}

impl crate::vectored_traits::AsyncReadVectored for TcpReadHalf {
    fn poll_read_vectored(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        vec: &mut [std::io::IoSliceMut<'_>],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let res =
            std::task::ready!(std::pin::Pin::new(&mut this.inner).poll_read_vectored(cx, vec));
        this.on_read(&res, *res.as_ref().unwrap_or(&0));
        std::task::Poll::Ready(res)
    }
}

/// LocalTorrent E7: outgoing TCP from `SessionOptions::bind_ip`. The upstream connector always
/// binds the unspecified address.
async fn tcp_connect_from(
    ip: IpAddr,
    addr: SocketAddr,
) -> librqbit_dualstack_sockets::Result<tokio::net::TcpStream> {
    use librqbit_dualstack_sockets::Error;
    if ip.is_ipv6() != addr.is_ipv6() {
        return Err(Error::Connect(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("peer {addr} is not reachable from bind_ip {ip}"),
        )));
    }
    let sock = if ip.is_ipv6() {
        tokio::net::TcpSocket::new_v6()
    } else {
        tokio::net::TcpSocket::new_v4()
    }
    .map_err(Error::SocketNew)?;
    sock.bind(SocketAddr::new(ip, 0)).map_err(Error::Bind)?;
    sock.connect(addr).await.map_err(Error::Connect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// uTP header (BEP 29) with a 1 MiB window.
    fn utp_hdr(t: u8, conn: u16, seq: u16, ack: u16) -> Vec<u8> {
        let mut b = vec![(t << 4) | 1, 0];
        b.extend(conn.to_be_bytes());
        b.extend(1u32.to_be_bytes());
        b.extend(0u32.to_be_bytes());
        b.extend(1_048_576u32.to_be_bytes());
        b.extend(seq.to_be_bytes());
        b.extend(ack.to_be_bytes());
        b
    }

    /// Fake libtorrent with TCP disabled (qBittorrent "uTP only"): TCP is accepted and closed at
    /// once; uTP answers SYN like libtorrent (ST_STATE with conn_id = SYN conn_id, ack_nr = SYN
    /// seq_nr, its first ST_DATA reuses the ST_STATE seq_nr) and echoes data.
    async fn fake_utp_only_libtorrent() -> SocketAddr {
        let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        let udp = tokio::net::UdpSocket::bind(addr).await.unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = tcp.accept().await {
                drop(s);
            }
        });
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let (mut conn, mut seq) = (0u16, 40000u16);
            loop {
                let (n, from) = udp.recv_from(&mut buf).await.unwrap();
                let c = u16::from_be_bytes([buf[2], buf[3]]);
                let s = u16::from_be_bytes([buf[16], buf[17]]);
                match buf[0] >> 4 {
                    4 => {
                        conn = c;
                        udp.send_to(&utp_hdr(2, conn, seq, s), from).await.unwrap();
                    }
                    0 if c == conn.wrapping_add(1) => {
                        let (mut off, mut next) = (20, buf[1]);
                        while next != 0 {
                            next = buf[off];
                            off += 2 + buf[off + 1] as usize;
                        }
                        udp.send_to(&utp_hdr(2, conn, seq, s), from).await.unwrap();
                        let mut p = utp_hdr(0, conn, seq, s);
                        p.extend_from_slice(&buf[off..n]);
                        seq = seq.wrapping_add(1);
                        udp.send_to(&p, from).await.unwrap();
                    }
                    _ => {}
                }
            }
        });
        addr
    }

    #[tokio::test]
    async fn test_utp_after_peer_closed_tcp_without_data() {
        let peer = fake_utp_only_libtorrent().await;
        let utp = UtpSocketUdp::new_udp("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let c = StreamConnector::new(StreamConnectorArgs {
            enable_tcp: true,
            utp_socket: Some(utp),
            ..Default::default()
        })
        .await
        .unwrap();

        // First attempt: TCP wins the race and the peer closes it without a byte.
        let (kind, mut r, w) = c.connect(peer).await.unwrap();
        assert!(matches!(kind, ConnectionKind::Tcp), "{kind}");
        let mut b = [0u8; 1];
        assert!(!matches!(r.read(&mut b).await, Ok(1)));
        drop((r, w));

        // Retry: uTP goes first and works.
        let (kind, mut r, mut w) = tokio::time::timeout(Duration::from_secs(5), c.connect(peer))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(kind, ConnectionKind::Utp), "{kind}");
        w.write_all(b"handshake").await.unwrap();
        let mut got = [0u8; 9];
        tokio::time::timeout(Duration::from_secs(5), r.read_exact(&mut got))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&got, b"handshake");
    }

    #[tokio::test]
    async fn test_tcp_connect_from_refuses_other_family() {
        let ip: IpAddr = [127, 0, 0, 2].into();
        let err = tcp_connect_from(ip, "[::1]:1".parse().unwrap())
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("not reachable from bind_ip"),
            "{err}"
        );
    }

    #[test]
    fn test_parse_socks5() {
        let c = SocksProxyConfig::parse("socks5://myhost:1234").unwrap();
        assert_eq!(c.host, "myhost");
        assert_eq!(c.port, 1234);
        assert_eq!(c.username_password, None);
    }

    #[test]
    fn test_parse_socks5h() {
        let c = SocksProxyConfig::parse("socks5h://myhost:1234").unwrap();
        assert_eq!(c.host, "myhost");
        assert_eq!(c.port, 1234);
    }

    #[test]
    fn test_parse_with_password() {
        let c = SocksProxyConfig::parse("socks5h://user:pass@myhost:1234").unwrap();
        assert_eq!(c.host, "myhost");
        assert_eq!(c.port, 1234);
        assert_eq!(
            c.username_password,
            Some(("user".to_owned(), "pass".to_owned()))
        );
    }

    #[test]
    fn test_parse_rejects_other_schemes() {
        for url in [
            "http://myhost:1234",
            "socks4://myhost:1234",
            "socks4a://myhost:1234",
        ] {
            assert!(SocksProxyConfig::parse(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn test_parse_rejects_garbage() {
        assert!(SocksProxyConfig::parse("not a url").is_err());
        assert!(SocksProxyConfig::parse("socks5://").is_err());
    }
}
