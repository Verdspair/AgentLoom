use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use crate::diagnostics::is_fakeip_v4;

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
    let octets = ip.octets();
    if octets[0] == 100 && (octets[1] & 0b1100_0000) == 64 {
        return true;
    }
    true
}

fn lan_priority(ip: Ipv4Addr) -> u8 {
    let o = ip.octets();
    if o[0] == 192 && o[1] == 168 {
        0
    } else if o[0] == 10 {
        1
    } else if o[0] == 172 && (16..=31).contains(&o[1]) {
        2
    } else if o[0] == 100 && (o[1] & 0b1100_0000) == 64 {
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
    ips.sort_by_key(|ip| (lan_priority(*ip), *ip));
    ips.dedup();
    ips
}

pub fn detect_lan_ipv4s() -> Vec<Ipv4Addr> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let v4s = ifaces.into_iter().filter_map(|iface| {
        if iface.is_loopback() {
            return None;
        }
        match iface.ip() {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        }
    });
    rank_lan_ipv4s(v4s)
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
            ]
        );
    }

    #[test]
    fn resolves_specific_bind_addr_verbatim() {
        let addr: SocketAddr = "127.0.0.1:18790".parse().unwrap();
        let (primary, all) = resolve_advertised_urls(addr);
        assert_eq!(primary, "http://127.0.0.1:18790");
        assert_eq!(all, vec!["http://127.0.0.1:18790"]);
    }
}
