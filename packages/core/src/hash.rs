/// 128 bits that name contents. In text, it is written as 32 lowercase hex characters.
pub type Hash = [u8; 16];

/// Hashes a record as a sync sends it: its key (keys.rs) and its text. Sync takes equal hashes to
/// mean equal records, so this hash must resist made-up collisions.
pub fn record_hash(key: &[u8], text: &[u8]) -> [u8; 32] {
    *blake3::Hasher::new().update(key).update(text).finalize().as_bytes()
}

/// The hashes of some records, added up, and how many there are. The order does not matter, and a
/// sum changes with one record by adding and taking away one hash. So a tree can keep the sum of
/// every part of itself, and two trees of different shapes give one set of records the same sum.
///
/// Someone who may write any records they like can, with a lot of computing, make two sets with one
/// sum. Then two copies would look the same and would not be. It is no way to change a record.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sum {
    pub count: u64,
    /// 256 bits, the lowest 64 first. It wraps around.
    total: [u64; 4],
}

impl Sum {
    pub const BYTES: usize = 40;

    /// The sum of one record, from its hash.
    pub fn of(hash: &[u8]) -> Sum {
        Sum {
            count: 1,
            ..Sum::from_bytes(&[&[0; 8], hash].concat())
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Sum {
        let word = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("8 bytes"));
        Sum {
            count: word(0),
            total: [word(1), word(2), word(3), word(4)],
        }
    }

    pub fn to_bytes(self) -> [u8; Sum::BYTES] {
        let mut bytes = [0; Sum::BYTES];
        bytes[..8].copy_from_slice(&self.count.to_le_bytes());
        for (i, word) in self.total.iter().enumerate() {
            bytes[8 * i + 8..8 * i + 16].copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    pub fn plus(self, other: Sum) -> Sum {
        Sum {
            count: self.count.wrapping_add(other.count),
            total: add(self.total, other.total, false),
        }
    }

    pub fn minus(self, other: Sum) -> Sum {
        Sum {
            count: self.count.wrapping_sub(other.count),
            total: add(self.total, other.total.map(|word| !word), true),
        }
    }

    /// What two copies compare, or `None` for no records. It is a hash of the sum, so it gives away
    /// less than the sum does to someone looking for two sets with one sum.
    pub fn fingerprint(self) -> Option<Hash> {
        let hash = blake3::hash(&self.to_bytes());
        (self.count > 0).then(|| hash.as_bytes()[..16].try_into().expect("a digest has 32 bytes"))
    }
}

fn add(a: [u64; 4], b: [u64; 4], mut carry: bool) -> [u64; 4] {
    std::array::from_fn(|i| {
        let (word, over) = a[i].overflowing_add(b[i]);
        let (word, over_again) = word.overflowing_add(carry.into());
        carry = over || over_again;
        word
    })
}

pub fn hex(bytes: &[u8]) -> String {
    let digit = |half: u8| char::from(b"0123456789abcdef"[usize::from(half)]);
    bytes.iter().flat_map(|byte| [digit(byte >> 4), digit(byte & 15)]).collect()
}

/// Accepts lowercase only, as `hex` writes it, so each hash has one spelling.
pub fn parse_hex(text: &str) -> Option<Hash> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut hash = [0; 16];
    if text.len() != 32 {
        return None;
    }
    for (byte, pair) in hash.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(hash)
}
