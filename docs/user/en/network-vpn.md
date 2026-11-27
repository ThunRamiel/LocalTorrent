# Network and VPN

[← Contents](README.md)

## Pinning traffic to an interface (kill switch)

If you use a VPN, you can pin all BitTorrent traffic to the VPN's network interface. LocalTorrent then never sends data through another interface, even if the VPN disconnects.

1. Open **Settings → Network → Network interface (VPN)**.
2. In **Pin traffic to interface**, pick your VPN's interface from the list (the list comes from the system; for example your provider's WireGuard/OpenVPN adapter). **None: any interface** means no pinning.
3. **Restart required** appears. Close LocalTorrent and start it again (the app has no restart button).

After the restart the status bar shows **Pinned: name address**. All BitTorrent traffic (peers, DHT, trackers) leaves only through that interface's address.

### When the VPN goes away

- When the interface disappears or its address changes, **all transfers are paused** (kill switch). You see "Interface … is unavailable. All transfers are paused (kill switch).", and torrents show **Error** with **Interface down**.
- Nothing is sent through another interface.
- If the chosen interface is missing when the app starts, no torrent starts until the interface appears.

### When the interface returns

The option **Resume automatically when the interface returns** (off by default):

- **on**: transfers resume by themselves when the interface returns;
- **off**: torrents stay paused until you click **Resume**.

This setting also applies after a restart.

### Tip

If your VPN has dedicated P2P/torrent servers, pick one. Many VPNs block BitTorrent on their regular servers, and then nothing downloads (see [Troubleshooting](troubleshooting.md#no-p2p-connections--check-your-vpn)).

## Limitations

- **DNS:** lookups of tracker names (and DHT bootstrap servers) go through the Windows system resolver and may bypass the VPN. The BitTorrent traffic itself goes through the VPN, but a tracker's name may be visible to your DNS provider. qBittorrent behaves the same.
- **UPnP and LSD:** pinning turns off UPnP (automatic port forwarding in the router) and local peer discovery (LSD).
- **IPv4 only or IPv6 only:** when pinned to an IPv4 address, the session uses IPv4 only.
- **Advanced:** if you manually enabled the Windows "WeakHostSend" option on a physical network adapter, traffic could leave through it. LocalTorrent then writes a warning to its log. Windows has this option off by default.

## Other network settings

**Settings → Network** also has:

- **Listening port** (default 50413),
- **DHT**: find peers without a tracker (on by default),
- **UPnP**: forward the port in the router automatically (on by default; not available while pinned).

All settings in the **Network** section apply after the app restarts. PEX (peer exchange) is always on.

Next: [Troubleshooting](troubleshooting.md)
