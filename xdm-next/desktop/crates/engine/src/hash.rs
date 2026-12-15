//! File checksums (MD5, SHA-1, SHA-256, SHA-512, CRC32).

use std::io::Read;
use std::path::Path;

use sha2::Digest as _;

/// Normalise a user-supplied checksum to `algo:hex`. Accepts `sha256:…`,
/// `SHA-256=…`, or bare hex (the algorithm follows from its length).
pub fn parse(input: &str) -> Option<String> {
    let s = input.trim();
    let (algo, hex) = match s.split_once([':', '=']) {
        Some((a, h)) => (a.trim().to_ascii_lowercase().replace('-', ""), h.trim()),
        None => (String::new(), s),
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let by_len = match hex.len() {
        8 => "crc32",
        32 => "md5",
        40 => "sha1",
        64 => "sha256",
        128 => "sha512",
        _ => return None,
    };
    (algo.is_empty() || algo == by_len).then(|| format!("{by_len}:{}", hex.to_ascii_lowercase()))
}

/// As [`parse`], for a base64 digest from an HTTP header.
pub fn from_base64(algo: &str, value: &str) -> Option<String> {
    use base64::Engine as _;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .ok()?;
    parse(&format!("{algo}:{}", hex(&raw)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

enum Hasher {
    Crc(crc32fast::Hasher),
    Block(Block),
    S256(sha2::Sha256),
    S512(sha2::Sha512),
}

/// Compute a file's digest (blocking) and compare it to `expected`
/// (`algo:hex`). Returns the actual digest in the same form.
pub fn file_digest(path: &Path, algo: &str) -> std::io::Result<String> {
    let mut h = match algo {
        "crc32" => Hasher::Crc(crc32fast::Hasher::new()),
        "md5" => Hasher::Block(Block::md5()),
        "sha1" => Hasher::Block(Block::sha1()),
        "sha256" => Hasher::S256(sha2::Sha256::new()),
        "sha512" => Hasher::S512(sha2::Sha512::new()),
        _ => return Err(std::io::Error::other("unknown checksum type")),
    };
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let d = &buf[..n];
        match &mut h {
            Hasher::Crc(h) => h.update(d),
            Hasher::Block(h) => h.update(d),
            Hasher::S256(h) => h.update(d),
            Hasher::S512(h) => h.update(d),
        }
    }
    let digest = match h {
        Hasher::Crc(h) => format!("{:08x}", h.finalize()),
        Hasher::Block(h) => hex(&h.finish()),
        Hasher::S256(h) => hex(&h.finalize()),
        Hasher::S512(h) => hex(&h.finalize()),
    };
    Ok(format!("{algo}:{digest}"))
}

/// MD5 and SHA-1 share a 64-byte block structure. They're used only to detect
/// transfer damage, never for security.
struct Block {
    md5: bool,
    state: [u32; 5],
    buf: Vec<u8>,
    len: u64,
}

impl Block {
    fn md5() -> Self {
        Block { md5: true, state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0], buf: vec![], len: 0 }
    }

    fn sha1() -> Self {
        Block {
            md5: false,
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            buf: vec![],
            len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if !self.buf.is_empty() {
            let take = (64 - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() < 64 {
                return;
            }
            let b = std::mem::take(&mut self.buf);
            self.block(&b);
        }
        let mut blocks = data.chunks_exact(64);
        for b in &mut blocks {
            self.block(b);
        }
        self.buf.extend_from_slice(blocks.remainder());
    }

    fn finish(mut self) -> Vec<u8> {
        let bits = self.len * 8;
        let mut tail = vec![0x80u8];
        while (self.buf.len() + tail.len()) % 64 != 56 {
            tail.push(0);
        }
        tail.extend(if self.md5 { bits.to_le_bytes() } else { bits.to_be_bytes() });
        self.update(&tail);
        let words = if self.md5 { 4 } else { 5 };
        self.state[..words]
            .iter()
            .flat_map(|w| if self.md5 { w.to_le_bytes() } else { w.to_be_bytes() })
            .collect()
    }

    fn block(&mut self, b: &[u8]) {
        if self.md5 {
            self.md5_block(b)
        } else {
            self.sha1_block(b)
        }
    }

    fn md5_block(&mut self, b: &[u8]) {
        const SHIFT: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
        static K: std::sync::OnceLock<[u32; 64]> = std::sync::OnceLock::new();
        let k = K.get_or_init(|| {
            std::array::from_fn(|i| (((i + 1) as f64).sin().abs() * 4294967296.0) as u32)
        });
        let m: [u32; 16] =
            std::array::from_fn(|i| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
        let [mut a, mut bb, mut c, mut d, _] = self.state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((bb & c) | (!bb & d), i),
                1 => ((d & bb) | (!d & c), (5 * i + 1) % 16),
                2 => (bb ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (bb | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = bb;
            bb = bb.wrapping_add(f.rotate_left(SHIFT[i / 16][i % 4]));
        }
        for (s, v) in self.state.iter_mut().zip([a, bb, c, d]) {
            *s = s.wrapping_add(v);
        }
    }

    fn sha1_block(&mut self, b: &[u8]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut bb, mut c, mut d, mut e] = self.state;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => ((bb & c) | (!bb & d), 0x5a827999),
                1 => (bb ^ c ^ d, 0x6ed9eba1),
                2 => ((bb & c) | (bb & d) | (c & d), 0x8f1bbcdc),
                _ => (bb ^ c ^ d, 0xca62c1d6u32),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = bb.rotate_left(30);
            bb = a;
            a = t;
        }
        for (s, v) in self.state.iter_mut().zip([a, bb, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digests() {
        let p = std::env::temp_dir().join(format!("xdm-hash-{}", uuid::Uuid::new_v4()));
        std::fs::write(&p, b"abc").unwrap();
        for want in [
            "crc32:352441c2",
            "md5:900150983cd24fb0d6963f7d28e17f72",
            "sha1:a9993e364706816aba3e25717850c26c9cd0d89d",
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ] {
            let algo = want.split(':').next().unwrap();
            assert_eq!(file_digest(&p, algo).unwrap(), want);
        }
        // Lengths around the padding boundary.
        std::fs::write(&p, vec![b'a'; 1_000_000]).unwrap();
        assert_eq!(file_digest(&p, "md5").unwrap(), "md5:7707d6ae4e027c70eea2a935c2296f21");
        assert_eq!(
            file_digest(&p, "sha1").unwrap(),
            "sha1:34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn parses_common_notations() {
        let md5 = "900150983CD24FB0D6963F7D28E17F72";
        let want = Some(format!("md5:{}", md5.to_lowercase()));
        assert_eq!(parse(md5), want);
        assert_eq!(parse(&format!("MD5={md5}")), want);
        assert_eq!(parse(&format!("sha1:{md5}")), None);
        assert_eq!(parse("nonsense"), None);
        assert_eq!(from_base64("md5", "kAFQmDzST7DWlj99KOF/cg=="), want);
    }
}
