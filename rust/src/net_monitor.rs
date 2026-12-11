use std::collections::HashSet;
use std::net::Ipv4Addr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AndroidNetworkHints {
    pub station_ifaces: Vec<String>,
    pub station_ips: Vec<Ipv4Addr>,
    pub hotspot_ifaces: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveEndpoint {
    pub ip: Ipv4Addr,
    pub iface_name: String,
    pub iface_index: u32,
    pub is_hotspot: bool,
}

#[derive(Clone, Debug)]
pub struct NetInterface {
    pub name: String,
    pub index: u32,
    pub ip: Ipv4Addr,
}

pub fn is_site_local_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

pub fn is_wifi_or_ap_iface_name(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "wlan", "swlan", "ap", "softap", "wifi", "wigig", "wl", "mlan", "tiwlan", "br-wlan",
        "brwifi",
    ];
    PREFIXES.iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    })
}

pub fn select_endpoint(
    interfaces: &[NetInterface],
    hints: &AndroidNetworkHints,
) -> Option<ActiveEndpoint> {
    let station_ips: HashSet<Ipv4Addr> = hints.station_ips.iter().copied().collect();
    let hotspot_names: HashSet<&str> = hints.hotspot_ifaces.iter().map(String::as_str).collect();

    // 1. Confirmed hotspot / tethered interfaces first.
    for iface in interfaces {
        if hotspot_names.contains(iface.name.as_str()) && is_site_local_v4(iface.ip) {
            return Some(ActiveEndpoint {
                ip: iface.ip,
                iface_name: iface.name.clone(),
                iface_index: iface.index,
                is_hotspot: true,
            });
        }
    }

    // 2. If Android hasn't named a tethered interface yet, match Wi-Fi/SoftAP names whose IP
    //    is site-local and distinct from known Wi-Fi station addresses.
    if hotspot_names.is_empty() {
        for iface in interfaces {
            if is_wifi_or_ap_iface_name(&iface.name)
                && is_site_local_v4(iface.ip)
                && !station_ips.contains(&iface.ip)
            {
                return Some(ActiveEndpoint {
                    ip: iface.ip,
                    iface_name: iface.name.clone(),
                    iface_index: iface.index,
                    is_hotspot: true,
                });
            }
        }
    }

    // 3. Fall back to active Wi-Fi station interfaces reported by ConnectivityManager.
    for station_name in hints.station_ifaces.iter().rev() {
        for iface in interfaces {
            if &iface.name == station_name && !iface.ip.is_link_local() && !iface.ip.is_loopback() {
                if station_ips.is_empty() || station_ips.contains(&iface.ip) {
                    return Some(ActiveEndpoint {
                        ip: iface.ip,
                        iface_name: iface.name.clone(),
                        iface_index: iface.index,
                        is_hotspot: false,
                    });
                }
            }
        }
    }

    // 4. Last fallback if ConnectivityManager didn't provide interface names yet.
    for ip in hints.station_ips.iter().rev() {
        if let Some(iface) = interfaces.iter().find(|i| &i.ip == ip && !ip.is_link_local()) {
            return Some(ActiveEndpoint {
                ip: iface.ip,
                iface_name: iface.name.clone(),
                iface_index: iface.index,
                is_hotspot: false,
            });
        }
    }

    None
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn list_ipv4_interfaces() -> Vec<NetInterface> {
    use std::ffi::CStr;

    let mut out = Vec::new();
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 || ifap.is_null() {
            return out;
        }
        let mut cursor = ifap;
        while !cursor.is_null() {
            let ifa = &*cursor;
            let flags = ifa.ifa_flags;
            let up = (flags & (libc::IFF_UP as u32)) != 0;
            let loopback = (flags & (libc::IFF_LOOPBACK as u32)) != 0;
            if up && !loopback && !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
                let sa = &*ifa.ifa_addr;
                if sa.sa_family as i32 == libc::AF_INET {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    if !ip.is_unspecified() && !ip.is_loopback() {
                        let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                        let index = libc::if_nametoindex(ifa.ifa_name);
                        out.push(NetInterface { name, index, ip });
                    }
                }
            }
            cursor = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    out
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
pub fn list_ipv4_interfaces() -> Vec<NetInterface> {
    Vec::new()
}

/// Async Netlink watcher (`NETLINK_ROUTE`: `RTMGRP_LINK | RTMGRP_IPV4_IFADDR`) that fires
/// instantaneously when interfaces or IPv4 addresses appear/disappear on Android/Linux.
#[cfg(any(target_os = "android", target_os = "linux"))]
pub async fn run_netlink_watcher(notify: tokio::sync::mpsc::UnboundedSender<()>) {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use tokio::io::unix::AsyncFd;

    let fd = unsafe {
        let sock = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        );
        if sock < 0 {
            log::warn!(
                "Could not open AF_NETLINK socket ({}); falling back to Android callbacks",
                std::io::Error::last_os_error()
            );
            return;
        }
        const RTMGRP_LINK: u32 = 1;
        const RTMGRP_IPV4_IFADDR: u32 = 0x10;
        let mut addr: libc::sockaddr_nl = std::mem::zeroed();
        addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        addr.nl_groups = RTMGRP_LINK | RTMGRP_IPV4_IFADDR;
        if libc::bind(
            sock,
            &addr as *const libc::sockaddr_nl as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        ) < 0
        {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::PermissionDenied {
                log::info!("AF_NETLINK bind restricted by SELinux; using Android network callbacks");
            } else {
                log::warn!("Could not bind AF_NETLINK socket ({err})");
            }
            libc::close(sock);
            return;
        }
        OwnedFd::from_raw_fd(sock)
    };

    let Ok(async_fd) = (unsafe {
        AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
    }) else {
        return;
    };

    let mut buf = [0u8; 8192];
    loop {
        let Ok(mut guard) = async_fd.readable().await else {
            break;
        };
        let mut changed = false;
        loop {
            let n = unsafe {
                libc::recv(
                    async_fd.get_ref().as_raw_fd(),
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                    0,
                )
            };
            if n > 0 {
                changed = true;
            } else if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::WouldBlock {
                    guard.clear_ready();
                    break;
                }
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            } else {
                return;
            }
        }
        if changed && notify.send(()).is_err() {
            break;
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
pub async fn run_netlink_watcher(_notify: tokio::sync::mpsc::UnboundedSender<()>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_hotspot_over_station_wifi() {
        let ifaces = vec![
            NetInterface {
                name: "wlan0".into(),
                index: 10,
                ip: Ipv4Addr::new(192, 168, 1, 50),
            },
            NetInterface {
                name: "swlan0".into(),
                index: 11,
                ip: Ipv4Addr::new(192, 168, 43, 1),
            },
        ];
        let hints = AndroidNetworkHints {
            station_ifaces: vec!["wlan0".into()],
            station_ips: vec![Ipv4Addr::new(192, 168, 1, 50)],
            hotspot_ifaces: vec!["swlan0".into()],
        };
        let ep = select_endpoint(&ifaces, &hints).unwrap();
        assert!(ep.is_hotspot);
        assert_eq!(ep.ip, Ipv4Addr::new(192, 168, 43, 1));
    }

    #[test]
    fn selects_unconfirmed_softap_distinct_from_station_ip() {
        let ifaces = vec![
            NetInterface {
                name: "wlan0".into(),
                index: 10,
                ip: Ipv4Addr::new(192, 168, 1, 50),
            },
            NetInterface {
                name: "ap0".into(),
                index: 12,
                ip: Ipv4Addr::new(192, 168, 120, 1),
            },
        ];
        let hints = AndroidNetworkHints {
            station_ifaces: vec!["wlan0".into()],
            station_ips: vec![Ipv4Addr::new(192, 168, 1, 50)],
            hotspot_ifaces: vec![],
        };
        let ep = select_endpoint(&ifaces, &hints).unwrap();
        assert!(ep.is_hotspot);
        assert_eq!(ep.iface_name, "ap0");
    }
}
