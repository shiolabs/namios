//! KDE Connect device certificates: self-signed EC P-256, common name = device id, pinned once
//! paired. DER written by hand, signed with ring.

use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const OID: u8 = 0x06;
const UTF8: u8 = 0x0c;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;

/// ecdsa-with-SHA256.
const ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
/// id-ecPublicKey.
const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
/// prime256v1.
const P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
/// commonName, organizationName, organizationalUnitName.
const CN: &[u8] = &[0x55, 0x04, 0x03];
const O: &[u8] = &[0x55, 0x04, 0x0a];
const OU: &[u8] = &[0x55, 0x04, 0x0b];

pub fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = content.len();
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let bytes: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
        out.push(0x80 | bytes.len() as u8);
        out.extend(bytes);
    }
    out.extend_from_slice(content);
    out
}

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(SEQUENCE, &parts.concat())
}

/// UTCTime for 1950–2049, GeneralizedTime otherwise.
fn time(seconds: i64) -> Vec<u8> {
    let (y, mo, d, h, mi, s) = civil(seconds);
    if (1950..2050).contains(&y) {
        tlv(UTC_TIME, format!("{:02}{mo:02}{d:02}{h:02}{mi:02}{s:02}Z", y % 100).as_bytes())
    } else {
        tlv(GENERALIZED_TIME, format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}Z").as_bytes())
    }
}

/// Howard Hinnant's civil-from-days algorithm.
fn civil(seconds: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rest / 3600) as u32, (rest % 3600 / 60) as u32, (rest % 60) as u32)
}

fn name(common: &str) -> Vec<u8> {
    let part = |oid: &[u8], value: &str| tlv(SET, &seq(&[tlv(OID, oid), tlv(UTF8, value.as_bytes())]));
    seq(&[part(CN, common), part(O, "KDE"), part(OU, "Kde connect")])
}

fn spki(point: &[u8]) -> Vec<u8> {
    let mut bits = vec![0u8];
    bits.extend_from_slice(point);
    seq(&[seq(&[tlv(OID, EC_PUBLIC_KEY), tlv(OID, P256)]), tlv(BIT_STRING, &bits)])
}

/// Key in PKCS#8, certificate in DER.
pub struct Identity {
    pub key: Vec<u8>,
    pub cert: Vec<u8>,
}

/// Valid from a year before `now` for ten years, as KDE Connect's own.
pub fn make(id: &str, now: i64) -> Result<Identity, String> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).map_err(|_| "no key")?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).map_err(|_| "a bad key")?;
    let mut serial = [0u8; 16];
    rng.fill(&mut serial).map_err(|_| "no random numbers")?;
    // Keep the serial positive with no leading zero byte.
    serial[0] = (serial[0] & 0x7f) | 0x40;
    let year = 365 * 86_400;
    let algorithm = seq(&[tlv(OID, ECDSA_SHA256)]);
    let tbs = seq(&[
        tlv(0xa0, &tlv(INTEGER, &[2])),
        tlv(INTEGER, &serial),
        algorithm.clone(),
        name(id),
        seq(&[time(now - year), time(now + 10 * year)]),
        name(id),
        spki(pair.public_key().as_ref()),
    ]);
    let signature = pair.sign(&rng, &tbs).map_err(|_| "couldn't sign")?;
    let mut bits = vec![0u8];
    bits.extend_from_slice(signature.as_ref());
    let cert = seq(&[tbs, algorithm, tlv(BIT_STRING, &bits)]);
    Ok(Identity { key: pkcs8.as_ref().to_vec(), cert })
}

/// Returns (tag, content, whole element, rest).
fn next(der: &[u8]) -> Option<(u8, &[u8], &[u8], &[u8])> {
    let tag = *der.first()?;
    let first = *der.get(1)?;
    let (len, head) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for b in der.get(2..2 + n)? {
            len = (len << 8) | *b as usize;
        }
        (len, 2 + n)
    };
    let whole = der.get(..head + len)?;
    Some((tag, &whole[head..], whole, &der[head + len..]))
}

/// Without the optional [0] version.
fn tbs_parts(cert: &[u8]) -> Option<Vec<(u8, &[u8], &[u8])>> {
    let (SEQUENCE, certificate, _, _) = next(cert)? else { return None };
    let (SEQUENCE, tbs, _, _) = next(certificate)? else { return None };
    let mut parts = Vec::new();
    let mut rest = tbs;
    while !rest.is_empty() {
        let (tag, inside, whole, after) = next(rest)?;
        parts.push((tag, inside, whole));
        rest = after;
    }
    if parts.first().is_some_and(|p| p.0 == 0xa0) {
        parts.remove(0);
    }
    Some(parts)
}

/// Matches Qt's `QSslKey::toDer` and Android's `getEncoded`.
pub fn public_key(cert: &[u8]) -> Option<Vec<u8>> {
    // serial, signature, issuer, validity, subject, subjectPublicKeyInfo
    tbs_parts(cert)?.get(5).map(|p| p.2.to_vec())
}

pub fn common_name(cert: &[u8]) -> Option<String> {
    let parts = tbs_parts(cert)?;
    let mut sets = parts.get(4)?.1;
    while !sets.is_empty() {
        let (_, set, _, after) = next(sets)?;
        sets = after;
        let (SEQUENCE, pair, _, _) = next(set)? else { continue };
        let (OID, oid, _, value) = next(pair)? else { continue };
        if oid == CN {
            let (_, text, _, _) = next(value)?;
            return Some(String::from_utf8_lossy(text).into_owned());
        }
    }
    None
}

/// First 8 hex digits of SHA-256 over both public keys (larger first) and the timestamp.
pub fn verification_key(ours: &[u8], theirs: &[u8], timestamp: i64) -> String {
    let (a, b) = if ours < theirs { (theirs, ours) } else { (ours, theirs) };
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(a);
    ctx.update(b);
    ctx.update(timestamp.to_string().as_bytes());
    ctx.finish().as_ref()[..4].iter().map(|b| format!("{b:02X}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_certificate_reads_back() {
        let id = "a1b2c3d4_e5f6_4a7b_8c9d_0e1f2a3b4c5d";
        let me = make(id, 1_765_000_000).unwrap();
        assert_eq!(common_name(&me.cert).as_deref(), Some(id));
        let key = public_key(&me.cert).unwrap();
        assert_eq!(key.len(), 91);
        assert_eq!(&key[..2], &[0x30, 0x59]);
        let der = rustls::pki_types::CertificateDer::from(me.cert.clone());
        assert!(webpki_takes(&der));
    }

    fn webpki_takes(der: &rustls::pki_types::CertificateDer<'_>) -> bool {
        rustls::server::ParsedCertificate::try_from(der).is_ok()
    }

    #[test]
    fn times_are_as_x509_writes_them() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_765_000_000), (2025, 12, 6, 5, 46, 40));
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(time(1_765_000_000), tlv(UTC_TIME, b"251206054640Z"));
        assert_eq!(time(2_556_143_999 + 1), tlv(GENERALIZED_TIME, b"20510101000000Z"));
    }

    #[test]
    fn long_lengths() {
        let big = vec![0u8; 300];
        let t = tlv(SEQUENCE, &big);
        assert_eq!(&t[..4], &[0x30, 0x82, 0x01, 0x2c]);
        let (tag, inside, _, rest) = next(&t).unwrap();
        assert_eq!((tag, inside.len(), rest.len()), (SEQUENCE, 300, 0));
    }

    #[test]
    fn the_code_is_the_same_both_ways() {
        let (a, b) = (vec![1u8, 2, 3], vec![1u8, 2, 4]);
        let one = verification_key(&a, &b, 1_765_000_000);
        assert_eq!(one, verification_key(&b, &a, 1_765_000_000));
        assert_eq!(one.len(), 8);
        assert_ne!(one, verification_key(&a, &b, 1_765_000_001));
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        ctx.update(&[1, 2, 4, 1, 2, 3]);
        ctx.update(b"1765000000");
        let want: String = ctx.finish().as_ref()[..4].iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(one, want);
    }
}
