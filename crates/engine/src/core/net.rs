//! Network adapters and the bind address for the VPN kill switch (contracts.md §12).

use std::net::IpAddr;

use network_interface::{NetworkInterface, NetworkInterfaceConfig};

use crate::api::{EngineError, NetInterface, NetworkError};

/// Adapters with their addresses. `id` is the adapter's friendly name on Windows.
pub fn list() -> Result<Vec<NetInterface>, EngineError> {
    let all = NetworkInterface::show()
        .map_err(|e| NetworkError::BindFailed(format!("cannot list network interfaces: {e}")))?;
    let mut out: Vec<NetInterface> = Vec::new();
    for i in all {
        let addrs = i.addr.iter().map(|a| a.ip().to_string());
        match out.iter_mut().find(|n| n.id == i.name) {
            Some(n) => n.addresses.extend(addrs),
            None => out.push(NetInterface {
                id: i.name.clone(),
                name: i.name,
                addresses: addrs.collect(),
                up: false,
            }),
        }
    }
    for n in &mut out {
        n.up = !n.addresses.is_empty();
    }
    Ok(out)
}

/// The address of adapter `id` to bind, or `None` if the adapter or its address is gone.
pub fn resolve(id: &str) -> Option<IpAddr> {
    let addrs: Vec<IpAddr> = NetworkInterface::show()
        .ok()?
        .into_iter()
        .filter(|i| i.name == id)
        .flat_map(|i| i.addr.into_iter().map(|a| a.ip()))
        .collect();
    pick(&addrs)
}

/// IPv4 first (VPNs usually assign one; an IPv4 bind makes the session IPv4-only). Otherwise a
/// global IPv6 address: link-local ones need a scope id, and loopback cannot reach peers.
pub fn pick(addrs: &[IpAddr]) -> Option<IpAddr> {
    let usable = |ip: &&IpAddr| !ip.is_unspecified() && !ip.is_multicast() && !ip.is_loopback();
    addrs
        .iter()
        .filter(usable)
        .find(|ip| ip.is_ipv4())
        .or_else(|| {
            addrs.iter().filter(usable).find(|ip| match ip {
                IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 != 0xfe80,
                IpAddr::V4(_) => false,
            })
        })
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_ipv4_then_global_ipv6() {
        let ll: IpAddr = "fe80::1".parse().unwrap();
        let g6: IpAddr = "2001:db8::5".parse().unwrap();
        let v4: IpAddr = "10.8.0.2".parse().unwrap();
        assert_eq!(pick(&[ll, g6, v4]), Some(v4));
        assert_eq!(pick(&[ll, g6]), Some(g6));
        assert_eq!(pick(&[ll]), None);
        assert_eq!(
            pick(&["127.0.0.1".parse().unwrap(), "0.0.0.0".parse().unwrap()]),
            None
        );
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn listing_adapters_works() {
        let l = list().unwrap();
        assert!(l.iter().all(|n| n.up == !n.addresses.is_empty()));
        // Unknown adapters never resolve.
        assert_eq!(resolve("no such adapter \u{1}"), None);
    }
}
