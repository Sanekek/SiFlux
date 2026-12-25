//! Checksums of archives. Lists of boards have SHA-256, and MD5 for a few older tools. MD5 only finds damage.
//! Nobody can change such an archive on its way either, because all of them come over HTTPS.
use ring::digest;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checksum {
    Sha256(String),
    Md5(String),
}

impl Checksum {
    /// Reads the form that Arduino's lists have, such as `SHA-256:` and its digits.
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, digits) = text.split_once(':')?;
        let digits = digits.trim().to_ascii_lowercase();
        let (checksum, length) = match kind.trim().to_ascii_uppercase().as_str() {
            "SHA-256" => (Self::Sha256 as fn(String) -> Self, 64),
            "MD5" => (Self::Md5 as fn(String) -> Self, 32),
            _ => return None,
        };
        (digits.len() == length && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| checksum(digits))
    }

    pub fn start(&self) -> Running {
        match self {
            Self::Sha256(_) => Running::Sha256(digest::Context::new(&digest::SHA256)),
            Self::Md5(_) => Running::Md5(Md5::default()),
        }
    }

    pub fn fits(&self, running: Running) -> bool {
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        match (self, running) {
            (Self::Sha256(expected), Running::Sha256(sum)) => *expected == hex(sum.finish().as_ref()),
            (Self::Md5(expected), Running::Md5(sum)) => *expected == hex(&sum.finish()),
            _ => false,
        }
    }
}

pub enum Running {
    Sha256(digest::Context),
    Md5(Md5),
}

impl Running {
    pub fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha256(sum) => sum.update(bytes),
            Self::Md5(sum) => sum.update(bytes),
        }
    }
}

/// RFC 1321.
pub struct Md5 {
    state: [u32; 4],
    rest: Vec<u8>,
    length: u64,
}

impl Default for Md5 {
    fn default() -> Self {
        Self { state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476], rest: vec![], length: 0 }
    }
}

impl Md5 {
    fn update(&mut self, bytes: &[u8]) {
        self.length = self.length.wrapping_add(bytes.len() as u64);
        self.rest.extend_from_slice(bytes);
        let whole = self.rest.len() / 64 * 64;
        for block in self.rest[..whole].as_chunks::<64>().0 {
            mix(&mut self.state, block);
        }
        self.rest.drain(..whole);
    }

    fn finish(mut self) -> [u8; 16] {
        let bits = self.length.wrapping_mul(8);
        let zeros = (119 - self.rest.len()) % 64;
        let end = [&[0x80][..], &vec![0; zeros], &bits.to_le_bytes()].concat();
        self.update(&end);
        let mut out = [0; 16];
        for (bytes, word) in out.as_chunks_mut().0.iter_mut().zip(self.state) {
            *bytes = word.to_le_bytes();
        }
        out
    }
}

fn mix(state: &mut [u32; 4], block: &[u8; 64]) {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let word = |i: usize| u32::from_le_bytes([0, 1, 2, 3].map(|n| block[i * 4 + n]));
    let [mut a, mut b, mut c, mut d] = *state;
    for i in 0..64 {
        let (f, at) = match i / 16 {
            0 => (b & c | !b & d, i),
            1 => (d & b | !d & c, (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), 7 * i % 16),
        };
        let constant = (((i + 1) as f64).sin().abs() * 4_294_967_296.) as u32;
        let sum = a.wrapping_add(f).wrapping_add(constant).wrapping_add(word(at));
        (a, d, c) = (d, c, b);
        b = b.wrapping_add(sum.rotate_left(TURNS[i / 16][i % 4]));
    }
    for (old, new) in state.iter_mut().zip([a, b, c, d]) {
        *old = old.wrapping_add(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_fit_only_the_same_bytes() {
        // From RFC 1321, and lengths around the end of a block from md5sum.
        let long = "1234567890".repeat(8);
        let full = "a".repeat(200_000);
        for (text, md5) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (&long, "57edf4a22be3c955ac49da2e2107b67a"),
            (&full[..55], "ef1772b6dff9a122358552954ad0df65"),
            (&full[..56], "3b0c8ac703f828b04c6c197006d17218"),
            (&full[..64], "014842d480b571495a4a0363793f7367"),
            (&full, "561b1994f6baacd6e5eaf4baaa12849f"),
        ] {
            let checksum = Checksum::parse(&format!("MD5:{}", md5.to_uppercase())).unwrap();
            for size in [1, 63, 64, 4096] {
                let mut sum = checksum.start();
                text.as_bytes().chunks(size).for_each(|part| sum.update(part));
                assert!(checksum.fits(sum), "{} bytes in parts of {size}", text.len());
            }
            let mut sum = checksum.start();
            sum.update(text.as_bytes());
            sum.update(b"x");
            assert!(!checksum.fits(sum));
        }
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let checksum = Checksum::parse(&format!("SHA-256:{sha}")).unwrap();
        let mut sum = checksum.start();
        sum.update(b"abc");
        assert!(checksum.fits(sum) && !checksum.fits(Running::Md5(Md5::default())));
        let odd = [format!("SHA-256:{}", &sha[1..]), format!("SHA-1:{}", &sha[..40]), sha.into(), "MD5:".into()];
        assert!(odd.iter().all(|text| Checksum::parse(text).is_none()));
    }
}
