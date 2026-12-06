use sha2::{Digest, Sha256};

/// The first 128 bits of a SHA-256 digest. In text, it is written as 32 lowercase hex characters.
pub type Hash = [u8; 16];

/// Hashes `parts` joined with nothing between them. Callers that hash different kinds of thing
/// start with a tag (`"N "`, `"B "`, `"F "`), so no two kinds can share a hash.
pub fn hash_of(parts: &[&[u8]]) -> Hash {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    let mut hash = [0; 16];
    hash.copy_from_slice(&hasher.finalize()[..16]);
    hash
}

const HEX: &[u8; 16] = b"0123456789abcdef";

pub fn write_hex(hash: &Hash, out: &mut Vec<u8>) {
    for byte in hash {
        out.push(HEX[(byte >> 4) as usize]);
        out.push(HEX[(byte & 15) as usize]);
    }
}

pub fn hex(hash: &Hash) -> String {
    let mut out = Vec::with_capacity(32);
    write_hex(hash, &mut out);
    String::from_utf8(out).expect("hex digits are ASCII")
}

/// Accepts lowercase only, as `write_hex` writes it, so each hash has one spelling.
pub fn parse_hex(text: &[u8]) -> Option<Hash> {
    if text.len() != 32 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut hash = [0; 16];
    for (i, pair) in text.chunks(2).enumerate() {
        hash[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(hash)
}

/// Each level holds 1/32 of the keys of the level below. Changing this changes the shape of every
/// tree, and so every root hash.
const BITS_PER_LEVEL: u32 = 5;

/// A key's height in the tree. It depends only on the key's hash.
pub fn key_level(key: &str) -> u32 {
    let digest = Sha256::digest(key.as_bytes());
    let mut leading_zero_bits = 0;
    for byte in digest {
        if byte != 0 {
            leading_zero_bits += byte.leading_zeros();
            break;
        }
        leading_zero_bits += 8;
    }
    leading_zero_bits / BITS_PER_LEVEL
}
