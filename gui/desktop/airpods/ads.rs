//! AirPods' BLE "proximity pairing" advertisement (Apple type 0x07, length 0x19; BlueZ strips
//! the company ID). Bytes: 0 prefix, 1–2 model LE, 3 status (0x20 sender is left bud, 0x40 in
//! case, 0x02/0x08 in ear, 0x04 both in case), 4 bud battery nibbles (tenths, 15 unknown),
//! 5 charging (high) + case battery (low), 6 lid (0x08 closed). Per OpenPods and LibrePods.
//! Only complete messages with model 0x20xx count; other 0x07 shapes show phantom AirPods.

use crate::pods::Charge;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ad {
    pub model: u16,
    pub left: Option<Charge>,
    pub right: Option<Charge>,
    pub case: Option<Charge>,
    pub left_in_ear: bool,
    pub right_in_ear: bool,
    /// `lid_open` is only meaningful then.
    pub in_case: bool,
    pub lid_open: bool,
}

/// `None` for 15 (unknown) or anything above 10.
fn tenths(n: u8, charging: bool) -> Option<Charge> {
    (n <= 10).then(|| Charge { percent: u32::from(n) * 10, charging })
}

const STATUS: usize = 0x19;

/// `data` is a sequence of (type, length, body) messages.
pub fn parse(data: &[u8]) -> Option<Ad> {
    let mut at = 0;
    while at + 2 <= data.len() {
        let (kind, length) = (data[at], data[at + 1] as usize);
        let body = data.get(at + 2..(at + 2 + length).min(data.len()))?;
        if kind == 0x07 && length == STATUS && body.len() == STATUS {
            return proximity(body);
        }
        at += 2 + length;
    }
    None
}

fn proximity(p: &[u8]) -> Option<Ad> {
    let model = u16::from(p[1]) | u16::from(p[2]) << 8;
    if model >> 8 != 0x20 {
        return None;
    }
    let status = p[3];
    // If the sender is the right bud, the "left" fields describe the right one.
    let left_says = status & 0x20 != 0;
    let this_in_case = status & 0x40 != 0;
    let (high, low) = (p[4] >> 4, p[4] & 0x0f);
    let charging = p[5] >> 4;
    let (left_n, right_n) = if left_says { (high, low) } else { (low, high) };
    let (left_charging, right_charging) = if left_says { (charging & 0x1 != 0, charging & 0x2 != 0) } else { (charging & 0x2 != 0, charging & 0x1 != 0) };
    let swapped = left_says ^ this_in_case;
    let (left_in_ear, right_in_ear) = if swapped { (status & 0x08 != 0, status & 0x02 != 0) } else { (status & 0x02 != 0, status & 0x08 != 0) };
    Some(Ad {
        model,
        left: tenths(left_n, left_charging),
        right: tenths(right_n, right_charging),
        case: tenths(p[5] & 0x0f, charging & 0x4 != 0),
        left_in_ear,
        right_in_ear,
        in_case: this_in_case || status & 0x04 != 0 || status & 0x10 != 0,
        lid_open: p[6] & 0x08 == 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ad(body: &[u8]) -> Vec<u8> {
        let mut all = vec![0x07, 0x19];
        all.extend_from_slice(body);
        all.extend_from_slice(&[0u8; 16]);
        all
    }

    #[test]
    fn a_pair_in_their_shut_case() {
        // Captured from BlueZ for AirPods Pro 2: both in case, case 40% charging, lid closed.
        let data = [0x07, 0x19, 0x07, 0x14, 0x20, 0x35, 0xe4, 0xe4, 0x2f, 0x71, 0xbf, 0x96, 0x26, 0x88, 0x4b, 0x99, 0xce, 0xd9, 0x1f, 0xfd, 0x64, 0xdd, 0x7a, 0x95, 0x53, 0x3e, 0x61];
        let a = parse(&data).unwrap();
        assert_eq!(a.model, 0x2014);
        assert!(a.in_case && !a.lid_open);
        assert_eq!(a.case, Some(Charge { percent: 40, charging: true }));
    }

    #[test]
    fn both_in_ears_out_of_the_case() {
        let a = parse(&ad(&[0x01, 0x0e, 0x20, 0x2b, 0x99, 0x0f, 0x09, 0x00, 0x00])).unwrap();
        assert_eq!(a.model, 0x200E);
        assert_eq!(a.left, Some(Charge { percent: 90, charging: false }));
        assert_eq!(a.right, Some(Charge { percent: 90, charging: false }));
        assert_eq!(a.case, None);
        assert!(a.left_in_ear && a.right_in_ear);
        assert!(!a.in_case);
    }

    #[test]
    fn in_the_case_the_lid_open_and_charging() {
        // Right bud sending, so nibbles swap.
        let a = parse(&ad(&[0x01, 0x14, 0x20, 0x55, 0x8a, 0x37, 0x31, 0x00, 0x00])).unwrap();
        assert_eq!(a.model, 0x2014);
        assert_eq!(a.left, Some(Charge { percent: 100, charging: true }));
        assert_eq!(a.right, Some(Charge { percent: 80, charging: true }));
        assert_eq!(a.case, Some(Charge { percent: 70, charging: false }));
        assert!(a.in_case && a.lid_open);
        assert!(!a.left_in_ear && !a.right_in_ear);
        let shut = parse(&ad(&[0x01, 0x14, 0x20, 0x55, 0x8a, 0x37, 0x39, 0x00, 0x00])).unwrap();
        assert!(!shut.lid_open);
        assert!(parse(&ad(&[0x01, 0x14, 0x20, 0x55, 0x8a, 0x47, 0x31, 0x00, 0x00])).unwrap().case.unwrap().charging);
    }

    #[test]
    fn whats_not_it_is_nothing() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0x10, 0x05, 0x01, 0x18, 0x44, 0x00, 0x00]), None);
        assert_eq!(parse(&[0x07, 0x03, 0x01, 0x0e, 0x20]), None);
        assert_eq!(parse(&[0x07, 0x19, 0x01, 0x0e, 0x20, 0x2b, 0x99, 0x0f, 0x09]), None);
        let mut two = vec![0x10, 0x02, 0x01, 0x18];
        two.extend(ad(&[0x01, 0x0e, 0x20, 0x2b, 0x99, 0x0f, 0x09, 0x00, 0x00]));
        assert_eq!(parse(&two).map(|a| a.model), Some(0x200E));
        let a = parse(&ad(&[0x01, 0x99, 0x20, 0x2b, 0xc5, 0xff, 0x09, 0x00, 0x00])).unwrap();
        assert_eq!(a.model, 0x2099);
        assert_eq!((a.left, a.right.map(|c| c.percent)), (None, Some(50)));
    }

    #[test]
    fn only_a_whole_status_is_a_pairs_battery() {
        // iPhone pairing offer (0x07 0x11): must not read as "Left 0%, Right 80%".
        let mut offer = vec![0x07, 0x11, 0x01, 0x20, 0x00, 0x08, 0x00, 0x00];
        offer.extend_from_slice(&[0u8; 11]);
        assert_eq!(parse(&offer), None);
        let mut long = vec![0x07, 0x1a, 0x01, 0x14, 0x20, 0x55, 0x8a, 0x37, 0x31, 0x00, 0x00];
        long.extend_from_slice(&[0u8; 17]);
        assert_eq!(parse(&long), None);
        let mut short = ad(&[0x01, 0x14, 0x20, 0x55, 0x8a, 0x37, 0x31, 0x00, 0x00]);
        short.pop();
        assert_eq!(parse(&short), None);
        assert_eq!(parse(&ad(&[0x01, 0x14, 0x0e, 0x55, 0x8a, 0x37, 0x31, 0x00, 0x00])), None);
        assert_eq!(parse(&ad(&[0x01, 0x00, 0x00, 0x55, 0x08, 0x37, 0x31, 0x00, 0x00])), None);
        let mut both = offer.clone();
        both.extend(ad(&[0x01, 0x0e, 0x20, 0x2b, 0x99, 0x0f, 0x09, 0x00, 0x00]));
        assert_eq!(parse(&both).map(|a| a.model), Some(0x200E));
        assert!(parse(&ad(&[0x01, 0x14, 0x20, 0x55, 0x8a, 0x37, 0x31, 0x00, 0x00])).is_some());
    }
}
