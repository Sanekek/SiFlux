//! Checks Arduino's detached OpenPGP signature on the library index against
//! one pinned key. Supports exactly what Arduino publishes: a version 4 RSA
//! signature over a binary document with SHA-256 or SHA-512.
use crate::Result;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_2048_8192_SHA512, RsaPublicKeyComponents};

/// RSA modulus of Arduino's signing subkey DE5CC440A1571670AB6DB7C524A26BAD7F294291,
/// certified by 6B66C24D1EC6E1F36517AC607BAF404C2DFAB4AE, "Arduino LLC". Taken from
/// arduino-cli's `arduino_public.gpg.key` and checked against an installed index.
pub const ARDUINO: &str = "\
CAA1A8FF4BF9D0F0AC9EDBCA3B4D26E3E569DFEA04341F3E6ACE23AE5D87D62C2600DFF10B106144A1B52FF8B695A590\
D65C681F69DEE454800C235160EBE3FC1436193E1278D56C86E2BBB2187BEAAC1E1D04D40A392B1457471D10A2B6BF39\
CDF35D1A090A9406BCB06BDEF83A12A490C5E17D68884AD2686042669E2B458AD3CC0377DDA9C58D7070CE29A53E0E7C\
876D61B29A2DE2A9D73F914D0FF3B0E35E2ED361B60A8C3C3D4C7E77E17A939283BFDA2EC5725A2BFAAC18C6A64ACBEC\
776760D7086EA42BD93031E8B59FB8DFEFF77E5F80DBEB84ADE74B3A6F9E4D0F3140A8D0F576ED00548883C85271AA7F\
2450D1061F56CB839786038861D5A2473B7F58EBC00D2BB9EFEB1A2DF612A7B9087C326FBB08F2879102253316784272\
967A886089D61D5AB0FDB33737D35F27C2886ABB4D4E88F541D0BBAD04AEF7BD3ED66A1282B762BD6F8EEDC3760773B1\
57C1A2D4E4586E43B28879C54E7599F9A34E1524E6E7F9B8EA13CC5A2DF5C1920AF74833EDDEC8EB9A8BE33196702DFD\
656D81ACBBFE3A10DA882EAA3065D9C9476C0A7B66C15D0063CB7AD1A2EB31537CB443F21B81642436943FE6C45E6AF9\
C2B595D4DFCB64B83F2CA6B4DD536726C6EC4761A340C18E32B2D7210640B9AB1D8E2165C0DD38BC9FD9DB6A30B380DF\
08C3F10002A6636FDC79CD2312B606F5F116AC665618A56BBE46C494FC7E23C7";

/// Longer than any RSA signature packet this reads.
pub const LIMIT: usize = 4096;

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let hex = hex.trim();
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect()
}

struct Parsed<'a> {
    /// Version through hashed subpackets, which the signature also covers.
    hashed: &'a [u8],
    digest: u8,
    created: u64,
    value: Vec<u8>,
}

fn split(data: &[u8], at: usize) -> Option<(&[u8], &[u8])> {
    data.split_at_checked(at)
}

fn u16_at(data: &[u8]) -> Option<(usize, &[u8])> {
    let (n, rest) = split(data, 2)?;
    Some((usize::from(u16::from_be_bytes([n[0], n[1]])), rest))
}

/// An OpenPGP length in the encoding packets and subpackets share.
fn length(data: &[u8]) -> Option<(usize, &[u8])> {
    let (&first, rest) = data.split_first()?;
    match first {
        0..192 => Some((first.into(), rest)),
        192..224 => {
            let (&second, rest) = rest.split_first()?;
            Some(((usize::from(first) - 192) * 256 + usize::from(second) + 192, rest))
        }
        _ => None,
    }
}

fn parse(signature: &[u8]) -> Option<Parsed<'_>> {
    // One signature packet and nothing after it, with either header format.
    let (&tag, rest) = signature.split_first()?;
    let (size, body) = match tag {
        0xc2 => length(rest)?,
        0x88 => (usize::from(*rest.first()?), &rest[1..]),
        0x89 => u16_at(rest)?,
        _ => return None,
    };
    if body.len() != size {
        return None;
    }
    // Version 4, binary document, RSA, digest, hashed subpackets.
    let (&[4, 0, 1, digest], rest) = body.split_first_chunk::<4>()? else { return None };
    let (hashed_len, rest) = u16_at(rest)?;
    let (mut subpackets, rest) = split(rest, hashed_len)?;
    let hashed = &body[..6 + hashed_len];
    let mut created = None;
    while !subpackets.is_empty() {
        let (size, rest) = length(subpackets)?;
        let (packet, rest) = split(rest, size)?;
        if let Some((&kind, value)) = packet.split_first()
            && kind & 0x7f == 2
        {
            created = Some(u64::from(u32::from_be_bytes(value.try_into().ok()?)));
        }
        subpackets = rest;
    }
    let (unhashed_len, rest) = u16_at(rest)?;
    let (_, rest) = split(rest, unhashed_len)?;
    let (_, rest) = split(rest, 2)?;
    let (bits, value) = u16_at(rest)?;
    let exact = value.len() * 8 - value.first()?.leading_zeros() as usize;
    (bits == exact).then_some(())?;
    Some(Parsed { hashed, digest, created: created?, value: value.to_vec() })
}

/// Verify `data` and return when it was signed, in Unix seconds. `data` is unchanged afterwards.
pub fn verify(data: &mut Vec<u8>, signature: &[u8], modulus: &str) -> Result<u64> {
    let bad = "The library catalog is not signed by Arduino. Nothing was changed.";
    let n = bytes(modulus).ok_or(bad)?;
    let parsed = parse(signature).ok_or(bad)?;
    let algorithm = match parsed.digest {
        8 => &RSA_PKCS1_2048_8192_SHA256,
        10 => &RSA_PKCS1_2048_8192_SHA512,
        _ => return Err(bad.into()),
    };
    let mut value = vec![0; n.len().checked_sub(parsed.value.len()).ok_or(bad)?];
    value.extend(&parsed.value);
    let len = data.len();
    data.extend_from_slice(parsed.hashed);
    data.extend_from_slice(&[4, 0xff]);
    data.extend_from_slice(&(parsed.hashed.len() as u32).to_be_bytes());
    let ok = RsaPublicKeyComponents { n: &n[..], e: &[1, 0, 1][..] }.verify(algorithm, data, &value);
    data.truncate(len);
    ok.map_err(|_| bad)?;
    Ok(parsed.created)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::catalog::tests::{INDEX, KEY, SIGNATURE};

    #[test]
    fn accepts_only_the_signed_bytes_and_key() {
        let mut data = INDEX.to_vec();
        let created = verify(&mut data, SIGNATURE, KEY).unwrap();
        assert_eq!(created, 1_700_000_000);
        assert_eq!(data, INDEX, "the document is left as it was");
        assert!(verify(&mut data, SIGNATURE, ARDUINO).is_err(), "another key");
        let mut changed = INDEX.to_vec();
        changed[10] ^= 1;
        assert!(verify(&mut changed, SIGNATURE, KEY).is_err());
        assert!(verify(&mut Vec::new(), SIGNATURE, KEY).is_err());
        assert_eq!(bytes(ARDUINO).unwrap().len(), 512);
    }

    #[test]
    fn altered_signatures_fail_without_panicking() {
        let mut data = INDEX.to_vec();
        for len in 0..SIGNATURE.len() {
            assert!(verify(&mut data, &SIGNATURE[..len], KEY).is_err(), "cut at {len}");
        }
        assert!(verify(&mut data, &[SIGNATURE, b"x"].concat(), KEY).is_err());
        let unhashed = parse(SIGNATURE).unwrap().hashed.len() + 3;
        for at in 0..SIGNATURE.len() {
            let mut bad = SIGNATURE.to_vec();
            bad[at] ^= 1;
            let result = verify(&mut data, &bad, KEY);
            // Unhashed subpackets and the digest hint are not covered by the signature.
            assert!(result.is_err() || (unhashed..unhashed + 14).contains(&at), "byte {at}");
        }
    }
}
