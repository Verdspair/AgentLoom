use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use crate::diagnostics::is_fakeip_v4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanInterface {
    pub name: String,
    pub ip: Ipv4Addr,
    pub broadcast: Option<Ipv4Addr>,
    pub prefixlen: u8,
    pub is_overlay: bool,
}

pub fn is_cgnat_overlay_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (o[1] & 0b1100_0000) == 64
}

pub fn is_virtual_container_iface(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let prefixes = [
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "vethernet",
        "wsl",
        "kube",
        "cni",
        "flannel",
        "podman",
        "awdl",
        "llw",
        "anpi",
        "bridge",
    ];
    prefixes.iter().any(|p| lower.starts_with(p)) || lower.contains("hyper-v")
}

pub fn is_overlay_iface(name: &str, ip: Ipv4Addr) -> bool {
    if is_cgnat_overlay_v4(ip) {
        return true;
    }
    let lower = name.trim().to_ascii_lowercase();
    let tokens = [
        "tailscale",
        "utun",
        "wg",
        "wireguard",
        "zerotier",
        "zt",
        "tun",
        "tap",
        "radmin",
        "hamachi",
    ];
    tokens
        .iter()
        .any(|t| lower.starts_with(t) || lower.contains(t))
}

pub fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || is_fakeip_v4(IpAddr::V4(ip))
    {
        return false;
    }
    true
}

fn lan_priority(ip: Ipv4Addr, is_overlay: bool) -> u8 {
    if is_overlay {
        return 3;
    }
    let o = ip.octets();
    if o[0] == 192 && o[1] == 168 {
        0
    } else if o[0] == 10 {
        1
    } else if o[0] == 172 && (16..=31).contains(&o[1]) {
        2
    } else if is_cgnat_overlay_v4(ip) {
        3
    } else {
        4
    }
}

pub fn rank_lan_ipv4s(candidates: impl IntoIterator<Item = Ipv4Addr>) -> Vec<Ipv4Addr> {
    let mut ips: Vec<Ipv4Addr> = candidates
        .into_iter()
        .filter(|ip| is_usable_lan_ipv4(*ip))
        .collect();
    ips.sort_by_key(|ip| (lan_priority(*ip, is_cgnat_overlay_v4(*ip)), *ip));
    ips.dedup();
    ips
}

pub fn detect_lan_interfaces() -> Vec<LanInterface> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for iface in ifaces {
        if iface.is_loopback() || is_virtual_container_iface(&iface.name) {
            continue;
        }
        if let if_addrs::IfAddr::V4(v4) = iface.addr {
            if !is_usable_lan_ipv4(v4.ip) {
                continue;
            }
            let overlay = is_overlay_iface(&iface.name, v4.ip);
            let computed_broadcast = v4.broadcast.or_else(|| {
                if v4.prefixlen > 0 && v4.prefixlen < 32 {
                    let ip_u32 = u32::from(v4.ip);
                    let mask_u32 = u32::from(v4.netmask);
                    Some(Ipv4Addr::from(ip_u32 | !mask_u32))
                } else {
                    None
                }
            });
            items.push(LanInterface {
                name: iface.name,
                ip: v4.ip,
                broadcast: computed_broadcast,
                prefixlen: v4.prefixlen,
                is_overlay: overlay,
            });
        }
    }
    items.sort_by_key(|i| (lan_priority(i.ip, i.is_overlay), i.ip));
    items.dedup_by_key(|i| i.ip);
    items
}

pub fn detect_lan_ipv4s() -> Vec<Ipv4Addr> {
    detect_lan_interfaces().into_iter().map(|i| i.ip).collect()
}

pub fn detect_physical_lan_interfaces() -> Vec<LanInterface> {
    detect_lan_interfaces()
        .into_iter()
        .filter(|i| !i.is_overlay)
        .collect()
}

pub fn resolve_advertised_urls(bind_addr: SocketAddr) -> (String, Vec<String>) {
    let port = bind_addr.port();
    if !bind_addr.ip().is_unspecified() {
        let single = format!("http://{bind_addr}");
        return (single.clone(), vec![single]);
    }
    let urls: Vec<String> = detect_lan_ipv4s()
        .into_iter()
        .map(|ip| format!("http://{ip}:{port}"))
        .collect();
    if let Some(primary) = urls.first().cloned() {
        (primary, urls)
    } else {
        let fallback = format!("http://127.0.0.1:{port}");
        (fallback.clone(), vec![fallback])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_fakeip_loopback_link_local_and_prioritizes_private_lan() {
        let ranked = rank_lan_ipv4s([
            Ipv4Addr::new(127, 0, 0, 1),
            Ipv4Addr::new(0, 0, 0, 0),
            Ipv4Addr::new(169, 254, 10, 2),
            Ipv4Addr::new(198, 18, 0, 1),
            Ipv4Addr::new(198, 19, 0, 2),
            Ipv4Addr::new(100, 64, 12, 34),
            Ipv4Addr::new(172, 16, 5, 4),
            Ipv4Addr::new(10, 0, 0, 9),
            Ipv4Addr::new(192, 168, 50, 12),
            Ipv4Addr::new(192, 168, 50, 12),
        ]);
        assert_eq!(
            ranked,
            vec![
                Ipv4Addr::new(192, 168, 50, 12),
                Ipv4Addr::new(10, 0, 0, 9),
                Ipv4Addr::new(172, 16, 5, 4),
                Ipv4Addr::new(100, 64, 12, 34),
            ]
        );
    }

    #[test]
    fn classifies_virtual_container_and_overlay_interfaces() {
        assert!(is_virtual_container_iface("docker0"));
        assert!(is_virtual_container_iface("vEthernet (Default Switch)"));
        assert!(is_virtual_container_iface("br-abc123"));
        assert!(!is_virtual_container_iface("en0"));
        assert!(!is_virtual_container_iface("WLAN"));

        assert!(is_overlay_iface("utun4", Ipv4Addr::new(100, 100, 1, 2)));
        assert!(is_overlay_iface("Tailscale", Ipv4Addr::new(100, 64, 0, 5)));
        assert!(!is_overlay_iface("en0", Ipv4Addr::new(192, 0, 2, 10)));
    }

    #[test]
    fn resolves_specific_bind_addr_verbatim() {
        let addr: SocketAddr = "127.0.0.1:18790".parse().unwrap();
        let (primary, all) = resolve_advertised_urls(addr);
        assert_eq!(primary, "http://127.0.0.1:18790");
        assert_eq!(all, vec!["http://127.0.0.1:18790"]);
    }
}
