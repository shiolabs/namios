//! AAP (Apple Accessory Protocol) over its own L2CAP channel (PSM 0x1001).
//! Packet formats follow LibrePods' "AAP Definitions": handshake, enable features, subscribe.
//! A non-raw L2CAP socket needs no privileges and BlueZ needs no changes.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

use crate::pods::{Charge, Noise};

pub const PSM: u16 = 0x1001;

/// Then a two-byte little-endian opcode.
const HEAD: [u8; 4] = [0x04, 0x00, 0x04, 0x00];

pub const HANDSHAKE: [u8; 16] = [0x00, 0x00, 0x04, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
/// Includes Lower Volume When You Speak notifications.
pub const FEATURES: [u8; 14] = [0x04, 0x00, 0x04, 0x00, 0x4d, 0x00, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
pub const NOTIFICATIONS: [u8; 10] = [0x04, 0x00, 0x04, 0x00, 0x0f, 0x00, 0xff, 0xff, 0xff, 0xff];

const BATTERY: u8 = 0x04;
const EARS: u8 = 0x06;
const CONTROL: u8 = 0x09;
const SPEAKING: u8 = 0x4b;
const RENAME: u8 = 0x1a;
const LISTENING: u8 = 0x0d;
const CONVERSATION: u8 = 0x28;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ear {
    In,
    Out,
    Case,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Batteries {
    pub left: Option<Charge>,
    pub right: Option<Charge>,
    pub case: Option<Charge>,
    pub single: Option<Charge>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Said {
    Battery(Batteries),
    /// Primary bud first, not left/right.
    Ears(Ear, Ear),
    Noise(Noise),
    Conversation(bool),
    /// 1–2: started talking, 8–9: stopped.
    Speaking(u8),
}

pub fn parse(p: &[u8]) -> Option<Said> {
    if p.len() < 6 || p[..4] != HEAD || p[5] != 0x00 {
        return None;
    }
    let body = &p[6..];
    match p[4] {
        // `count`, then 5 bytes each: component (1 single, 2 right, 4 left, 8 case), 01, percent,
        // state (1 charging, 2 not, 4 absent), 01.
        BATTERY => {
            let count = *body.first()? as usize;
            let mut all = Batteries::default();
            for part in body.get(1..1 + count * 5)?.chunks_exact(5) {
                let charge = (part[3] != 0x04 && part[2] <= 100).then(|| Charge { percent: u32::from(part[2]), charging: part[3] == 0x01 });
                match part[0] {
                    0x01 => all.single = charge,
                    0x02 => all.right = charge,
                    0x04 => all.left = charge,
                    0x08 => all.case = charge,
                    _ => {}
                }
            }
            Some(Said::Battery(all))
        }
        EARS => {
            let ear = |b: u8| match b {
                0x00 => Some(Ear::In),
                0x01 => Some(Ear::Out),
                0x02 => Some(Ear::Case),
                _ => None,
            };
            Some(Said::Ears(ear(*body.first()?)?, ear(*body.get(1)?)?))
        }
        CONTROL => match (*body.first()?, *body.get(1)?) {
            (LISTENING, mode) => Noise::of_byte(mode).map(Said::Noise),
            (CONVERSATION, on) => Some(Said::Conversation(on == 0x01)),
            _ => None,
        },
        SPEAKING => body.get(3).map(|level| Said::Speaking(*level)),
        _ => None,
    }
}

fn control(what: u8, value: u8) -> Vec<u8> {
    let mut p = HEAD.to_vec();
    p.extend_from_slice(&[CONTROL, 0x00, what, value, 0x00, 0x00, 0x00]);
    p
}

pub fn noise(mode: Noise) -> Vec<u8> {
    control(LISTENING, mode.byte())
}

/// On is 1, off is 2.
pub fn conversation(on: bool) -> Vec<u8> {
    control(CONVERSATION, if on { 0x01 } else { 0x02 })
}

/// Applies on all paired devices; name truncated to 32 bytes.
pub fn rename(name: &str) -> Vec<u8> {
    let name: Vec<u8> = name.bytes().take(32).collect();
    let mut p = HEAD.to_vec();
    p.extend_from_slice(&[RENAME, 0x00, 0x01, name.len() as u8, 0x00]);
    p.extend(name);
    p
}

/// Kernel byte order (reversed).
pub fn address_of(said: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = said.split(':').map(|p| u8::from_str_radix(p, 16)).collect::<Result<_, _>>().ok()?;
    let mut out: [u8; 6] = parts.try_into().ok()?;
    out.reverse();
    Some(out)
}

#[repr(C)]
struct SockaddrL2 {
    family: libc::sa_family_t,
    psm: u16,
    bdaddr: [u8; 6],
    cid: u16,
    bdaddr_type: u8,
}

const BTPROTO_L2CAP: libc::c_int = 0;
const BDADDR_BREDR: u8 = 0;

fn timeout(fd: &OwnedFd, option: libc::c_int, length: Duration) {
    let tv = libc::timeval { tv_sec: length.as_secs() as libc::time_t, tv_usec: length.subsec_micros() as libc::suseconds_t };
    unsafe { libc::setsockopt(fd.as_raw_fd(), libc::SOL_SOCKET, option, &tv as *const _ as *const libc::c_void, std::mem::size_of::<libc::timeval>() as libc::socklen_t) };
}

/// Send/connect timeout 8 s; each read waits at most `wait`.
pub fn open(address: &str, wait: Duration) -> io::Result<OwnedFd> {
    let bdaddr = address_of(address).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not an address"))?;
    let raw = unsafe { libc::socket(libc::AF_BLUETOOTH, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, BTPROTO_L2CAP) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    // Bounds connect too, instead of the kernel's 40 s default.
    timeout(&fd, libc::SO_SNDTIMEO, Duration::from_secs(8));
    timeout(&fd, libc::SO_RCVTIMEO, wait);
    let to = SockaddrL2 { family: libc::AF_BLUETOOTH as libc::sa_family_t, psm: PSM.to_le(), bdaddr, cid: 0, bdaddr_type: BDADDR_BREDR };
    let done = unsafe { libc::connect(fd.as_raw_fd(), &to as *const SockaddrL2 as *const libc::sockaddr, std::mem::size_of::<SockaddrL2>() as libc::socklen_t) };
    if done < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd)
}

pub fn send(fd: &OwnedFd, packet: &[u8]) -> io::Result<()> {
    let sent = unsafe { libc::send(fd.as_raw_fd(), packet.as_ptr() as *const libc::c_void, packet.len(), libc::MSG_NOSIGNAL) };
    if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// `Ok(None)` on read timeout, an error once the channel is closed.
pub fn receive(fd: &OwnedFd) -> io::Result<Option<Vec<u8>>> {
    let mut buffer = [0u8; 1024];
    let n = unsafe { libc::recv(fd.as_raw_fd(), buffer.as_mut_ptr() as *mut libc::c_void, buffer.len(), 0) };
    if n < 0 {
        let e = io::Error::last_os_error();
        return if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) { Ok(None) } else { Err(e) };
    }
    if n == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
    }
    Ok(Some(buffer[..n as usize].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battery_as_librepods_has_it() {
        // LibrePods' example: right 100%, left 99% charging, case 17%.
        let p = [0x04, 0x00, 0x04, 0x00, 0x04, 0x00, 0x03, 0x02, 0x01, 0x64, 0x02, 0x01, 0x04, 0x01, 0x63, 0x01, 0x01, 0x08, 0x01, 0x11, 0x02, 0x01];
        let Some(Said::Battery(b)) = parse(&p) else { panic!("not read") };
        assert_eq!(b.right, Some(Charge { percent: 100, charging: false }));
        assert_eq!(b.left, Some(Charge { percent: 99, charging: true }));
        assert_eq!(b.case, Some(Charge { percent: 17, charging: false }));
        assert_eq!(b.single, None);
        let gone = [0x04, 0x00, 0x04, 0x00, 0x04, 0x00, 0x01, 0x08, 0x01, 0x00, 0x04, 0x01];
        assert_eq!(parse(&gone), Some(Said::Battery(Batteries::default())));
        assert_eq!(parse(&p[..12]), None);
    }

    #[test]
    fn ears_noise_and_talking() {
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x06, 0x00, 0x00, 0x01]), Some(Said::Ears(Ear::In, Ear::Out)));
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x06, 0x00, 0x02, 0x02]), Some(Said::Ears(Ear::Case, Ear::Case)));
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x06, 0x00, 0x07, 0x00]), None);
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x0d, 0x02, 0x00, 0x00, 0x00]), Some(Said::Noise(Noise::Cancellation)));
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x0d, 0x04, 0x00, 0x00, 0x00]), Some(Said::Noise(Noise::Adaptive)));
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x28, 0x02, 0x00, 0x00, 0x00]), Some(Said::Conversation(false)));
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x4b, 0x00, 0x02, 0x00, 0x01, 0x01]), Some(Said::Speaking(1)));
        assert_eq!(parse(&[0x01, 0x00, 0x04, 0x00, 0x06, 0x00, 0x00, 0x00]), None);
        assert_eq!(parse(&[0x04, 0x00, 0x04, 0x00, 0x1d, 0x00, 0x00]), None);
    }

    #[test]
    fn what_theyre_told() {
        assert_eq!(noise(Noise::Transparency), [0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x0d, 0x03, 0x00, 0x00, 0x00]);
        assert_eq!(noise(Noise::Off), [0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x0d, 0x01, 0x00, 0x00, 0x00]);
        assert_eq!(conversation(true), [0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x28, 0x01, 0x00, 0x00, 0x00]);
        assert_eq!(rename("Pods"), [0x04, 0x00, 0x04, 0x00, 0x1a, 0x00, 0x01, 0x04, 0x00, b'P', b'o', b'd', b's']);
        assert_eq!(parse(&noise(Noise::Adaptive)), Some(Said::Noise(Noise::Adaptive)));
        assert_eq!(parse(&conversation(true)), Some(Said::Conversation(true)));
    }

    #[test]
    fn addresses_the_kernels_way() {
        assert_eq!(address_of("AA:BB:CC:DD:EE:01"), Some([0x01, 0xee, 0xdd, 0xcc, 0xbb, 0xaa]));
        assert_eq!(address_of("AA:BB"), None);
        assert_eq!(address_of("not:an:address:at:all:zz"), None);
        assert_eq!(std::mem::size_of::<SockaddrL2>(), 14);
    }
}
