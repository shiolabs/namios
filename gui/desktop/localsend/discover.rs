//! LocalSend device discovery: multicast announcements, plus probing the local /24 with
//! `register` where multicast fails. Physical networks only (no VPN, container or VM).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::protocol::{self, Info};
use super::send;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Net {
    pub address: Ipv4Addr,
    pub mask: Ipv4Addr,
}

fn not_nearby(name: &str) -> bool {
    ["lo", "docker", "br-", "virbr", "veth", "podman", "tailscale", "tun", "wg", "zt", "vmnet", "vboxnet", "cni", "flannel", "lxc", "incus"].iter().any(|p| name.starts_with(p))
}

pub fn nets() -> Vec<Net> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list`, freed below; entries are read only before that.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return out;
    }
    let mut at = list;
    while !at.is_null() {
        let a = unsafe { &*at };
        at = a.ifa_next;
        let up = a.ifa_flags & (libc::IFF_UP as u32) != 0 && a.ifa_flags & (libc::IFF_LOOPBACK as u32) == 0;
        if !up || a.ifa_addr.is_null() || a.ifa_netmask.is_null() || unsafe { (*a.ifa_addr).sa_family } != libc::AF_INET as u16 {
            continue;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(a.ifa_name) }.to_string_lossy();
        if not_nearby(&name) {
            continue;
        }
        let v4 = |p: *const libc::sockaddr| Ipv4Addr::from(u32::from_be(unsafe { (*(p as *const libc::sockaddr_in)).sin_addr.s_addr }));
        let net = Net { address: v4(a.ifa_addr), mask: v4(a.ifa_netmask) };
        if !out.contains(&net) {
            out.push(net);
        }
    }
    unsafe { libc::freeifaddrs(list) };
    out
}

/// Limited to this address's /24; bigger networks rely on announcements.
pub fn neighbours(net: Net) -> Vec<Ipv4Addr> {
    let mask = u32::from(net.mask).max(0xffff_ff00);
    let base = u32::from(net.address) & mask;
    let last = base | !mask;
    if last.saturating_sub(base) < 2 {
        return Vec::new();
    }
    (base + 1..last).map(Ipv4Addr::from).filter(|a| *a != net.address).collect()
}

/// SO_REUSEPORT so the receiver and the Nearby sheet can each have one. TTL 1.
pub fn group_socket(nets: &[Net]) -> std::io::Result<UdpSocket> {
    // SAFETY: a socket created and configured with libc, then owned by the UdpSocket.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let socket = unsafe { UdpSocket::from_raw_fd(fd) };
    let on: libc::c_int = 1;
    for option in [libc::SO_REUSEADDR, libc::SO_REUSEPORT] {
        unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, option, (&raw const on).cast(), std::mem::size_of::<libc::c_int>() as libc::socklen_t) };
    }
    let any = libc::sockaddr_in { sin_family: libc::AF_INET as u16, sin_port: protocol::PORT.to_be(), sin_addr: libc::in_addr { s_addr: 0 }, sin_zero: [0; 8] };
    if unsafe { libc::bind(fd, (&raw const any).cast(), std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut joined = false;
    for net in nets {
        joined |= socket.join_multicast_v4(&protocol::GROUP, &net.address).is_ok();
    }
    if !joined {
        socket.join_multicast_v4(&protocol::GROUP, &Ipv4Addr::UNSPECIFIED)?;
    }
    socket.set_multicast_ttl_v4(1)?;
    Ok(socket)
}

pub fn say(socket: &UdpSocket, nets: &[Net], datagram: &[u8]) {
    use std::os::fd::AsRawFd;
    for net in nets {
        let via = libc::in_addr { s_addr: u32::from(net.address).to_be() };
        // SAFETY: IP_MULTICAST_IF takes an in_addr.
        unsafe { libc::setsockopt(socket.as_raw_fd(), libc::IPPROTO_IP, libc::IP_MULTICAST_IF, (&raw const via).cast(), std::mem::size_of::<libc::in_addr>() as libc::socklen_t) };
        let _ = socket.send_to(datagram, protocol::group());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub ip: IpAddr,
    pub info: Info,
}

impl Device {
    pub fn at(&self) -> SocketAddr {
        SocketAddr::new(self.ip, self.info.port)
    }

    /// By fingerprint; the address can change.
    pub fn same(&self, other: &Device) -> bool {
        self.info.fingerprint == other.info.fingerprint
    }
}

/// Registering also makes this computer known to it. HTTPS, then plain HTTP.
pub fn ask(to: SocketAddr, me: &Info, wait: Duration) -> Option<Device> {
    for https in [true, false] {
        match send::post_json(to, https, protocol::REGISTER, &me.plain(), wait, wait) {
            Ok((200, body)) => {
                let mut info: Info = serde_json::from_slice(&body).ok()?;
                // The reply carries no port or protocol.
                info.port = to.port();
                info.protocol = if https { "https" } else { "http" }.into();
                return (!info.alias.trim().is_empty() && info.fingerprint != me.fingerprint).then(|| Device { ip: to.ip(), info });
            }
            Ok(_) => return None,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => return None,
            Err(_) => continue,
        }
    }
    None
}

#[derive(Default)]
pub struct Found {
    pub devices: Vec<Device>,
    heard: HashMap<String, Instant>,
}

impl Found {
    /// Returns whether it's new or changed.
    pub fn heard(&mut self, d: Device) -> bool {
        self.heard.insert(d.info.fingerprint.clone(), Instant::now());
        match self.devices.iter_mut().find(|e| e.same(&d)) {
            Some(e) if *e == d => false,
            Some(e) => {
                *e = d;
                true
            }
            None => {
                self.devices.push(d);
                self.devices.sort_by_key(|d| d.info.alias.to_lowercase());
                true
            }
        }
    }
}

/// `only` (for tests) probes just these addresses and skips multicast.
pub fn look(me: Info, only: Option<Vec<SocketAddr>>, stop: Arc<AtomicBool>, found: impl Fn(Device) + Send + Sync + 'static) {
    let found = Arc::new(found);
    if let Some(addresses) = only {
        for to in addresses {
            if let Some(d) = ask(to, &me, Duration::from_secs(2)) {
                found(d);
            }
        }
        return;
    }
    let nets = nets();
    if let Ok(socket) = group_socket(&nets) {
        let _ = socket.set_read_timeout(Some(Duration::from_millis(300)));
        let (me, stop, found, nets) = (me.clone(), stop.clone(), found.clone(), nets.clone());
        std::thread::spawn(move || {
            let datagram = me.datagram(true);
            let mut next = Instant::now();
            let mut times = 0;
            let mut buf = [0u8; 16 * 1024];
            while !stop.load(Ordering::Relaxed) {
                // Three times at first, then every 5 s, so a phone that just opened LocalSend hears one.
                if Instant::now() >= next {
                    say(&socket, &nets, &datagram);
                    times += 1;
                    next = Instant::now() + if times < 3 { Duration::from_millis(700) } else { Duration::from_secs(5) };
                }
                if let Ok((n, from)) = socket.recv_from(&mut buf)
                    && let Some(info) = protocol::heard(&buf[..n])
                    && info.fingerprint != me.fingerprint
                {
                    found(Device { ip: from.ip(), info });
                }
            }
        });
    }
    let queue: Arc<Mutex<Vec<Ipv4Addr>>> = Arc::new(Mutex::new(nets.iter().flat_map(|n| neighbours(*n)).rev().collect()));
    let workers: Vec<_> = (0..48)
        .map(|_| {
            let (queue, me, stop, found) = (queue.clone(), me.clone(), stop.clone(), found.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Some(ip) = queue.lock().ok().and_then(|mut q| q.pop()) else { break };
                    if let Some(d) = ask(SocketAddr::V4(SocketAddrV4::new(ip, protocol::PORT)), &me, Duration::from_millis(900)) {
                        found(d);
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_networks_neighbours() {
        let n = neighbours(Net { address: Ipv4Addr::new(192, 168, 1, 20), mask: Ipv4Addr::new(255, 255, 255, 0) });
        assert_eq!(n.len(), 253);
        assert_eq!(n[0], Ipv4Addr::new(192, 168, 1, 1));
        assert_eq!(*n.last().unwrap(), Ipv4Addr::new(192, 168, 1, 254));
        assert!(!n.contains(&Ipv4Addr::new(192, 168, 1, 20)));
        let n = neighbours(Net { address: Ipv4Addr::new(10, 1, 7, 9), mask: Ipv4Addr::new(255, 255, 0, 0) });
        assert_eq!((n.len(), n[0]), (253, Ipv4Addr::new(10, 1, 7, 1)));
        let n = neighbours(Net { address: Ipv4Addr::new(10, 0, 0, 1), mask: Ipv4Addr::new(255, 255, 255, 252) });
        assert_eq!(n, vec![Ipv4Addr::new(10, 0, 0, 2)]);
        assert!(neighbours(Net { address: Ipv4Addr::new(10, 0, 0, 1), mask: Ipv4Addr::new(255, 255, 255, 255) }).is_empty());
    }

    #[test]
    fn only_networks_nearby() {
        for name in ["wlp1s0", "enp3s0", "eth0", "wlan0"] {
            assert!(!not_nearby(name), "{name}");
        }
        for name in ["lo", "docker0", "br-12ab", "virbr0", "veth1", "tailscale0", "tun0", "wg0"] {
            assert!(not_nearby(name), "{name}");
        }
    }

    #[test]
    fn each_device_once() {
        let d = |alias: &str, fp: &str, ip: [u8; 4]| Device { ip: IpAddr::from(ip), info: Info { alias: alias.into(), fingerprint: fp.into(), ..Info::default() } };
        let mut found = Found::default();
        assert!(found.heard(d("Pixel", "a", [10, 0, 0, 2])));
        assert!(!found.heard(d("Pixel", "a", [10, 0, 0, 2])));
        assert!(found.heard(d("Ada's iPhone", "b", [10, 0, 0, 3])));
        assert!(found.heard(d("Pixel", "a", [10, 0, 0, 9])));
        assert_eq!(found.devices.iter().map(|d| d.info.alias.as_str()).collect::<Vec<_>>(), ["Ada's iPhone", "Pixel"]);
        assert_eq!(found.devices[1].ip, IpAddr::from([10, 0, 0, 9]));
    }
}
