// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! SHA-256, for checking a model file against the digest the mirror names.
//!
//! The compression function is `sha2`'s rather than a copy of it: `concat-host`
//! already links that crate, so a local hundred lines of FIPS 180-4 would be a
//! second implementation of one function in one process, and two
//! implementations of a hash are two things to keep correct.
//!
//! What this module keeps is the shape the rest of the monorepo calls: a digest
//! as lower-case hex, and a file digest that streams, because the file it is
//! pointed at is a 940 MB graph and nothing here should hold that in memory
//! twice. The vectors in the tests below are the standard's own, so the swap is
//! checked rather than assumed.

use std::io::Read;
use std::path::Path;

use sha2::Digest;

/// The digest of `bytes`, lower-case hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.hex()
}

/// The digest of the file at `path`, and its length in bytes.
pub fn hex_of_file(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    Ok((hasher.hex(), total))
}

/// A running SHA-256.
pub struct Sha256 {
    inner: sha2::Sha256,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// A hasher at the standard's starting state.
    pub fn new() -> Self {
        Self {
            inner: sha2::Sha256::new(),
        }
    }

    /// Feed more bytes in.
    pub fn update(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    /// The digest so far, lower-case hexadecimal. Consumes the hasher.
    pub fn hex(self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.inner.finalize() {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standards_own_vectors_come_out() {
        assert_eq!(
            hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn feeding_it_in_two_halves_gives_the_same_digest() {
        let whole = vec![b'x'; 1000];
        let mut hasher = Sha256::new();
        hasher.update(&whole[..1]);
        hasher.update(&whole[1..333]);
        hasher.update(&whole[333..]);
        assert_eq!(hasher.hex(), hex(&whole));
    }

    #[test]
    fn a_streamed_file_matches_the_bytes_in_one_piece() {
        let dir = std::env::temp_dir().join("vedit-speech-sha256");
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("streamed.bin");
        // Past one 64-byte block and past the 1 MiB read buffer, so the block
        // boundary and the refill are both exercised.
        let body = vec![0x5au8; (1 << 20) + 77];
        std::fs::write(&path, &body).expect("a fixture");
        let (digest, length) = hex_of_file(&path).expect("a digest");
        assert_eq!(length, body.len() as u64);
        assert_eq!(digest, hex(&body));
    }
}
