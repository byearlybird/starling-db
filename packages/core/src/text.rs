// `Text`, the string keys and values are held as, and the escaping a node's hashed text needs.
use std::ops::Range;
use std::rc::Rc;

/// A string that shares the bytes it was read with: every key and value of a node read from the
/// file points into that slot's one buffer, so reading a node copies none of them. Cloning shares
/// the buffer too. A `Text` keeps its whole buffer alive, so one made from a slot holds that slot.
#[derive(Clone)]
pub struct Text {
    /// Always UTF-8 from `start` to `end`: both ways to make a `Text` see to that.
    bytes: Rc<[u8]>,
    start: usize,
    end: usize,
}

impl Text {
    /// The text at `range` of `bytes`, or `None` if that is out of bounds or not UTF-8.
    pub fn slice(bytes: &Rc<[u8]>, range: Range<usize>) -> Option<Text> {
        std::str::from_utf8(bytes.get(range.clone())?).ok()?;
        Some(Text {
            bytes: bytes.clone(),
            start: range.start,
            end: range.end,
        })
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Text {
        Text {
            bytes: text.as_bytes().into(),
            start: 0,
            end: text.len(),
        }
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        // SAFETY: `slice` checked these bytes are in bounds and UTF-8, and `from` took them from a
        // `str`; nothing changes them or the range afterwards.
        unsafe { std::str::from_utf8_unchecked(self.bytes.get_unchecked(self.start..self.end)) }
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        **self == **other
    }
}

impl Eq for Text {}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self)
    }
}

// A node is hashed as space-separated text. Keys escape only the characters that would break
// that text.

pub fn escape_into(text: &str, out: &mut Vec<u8>) {
    for byte in text.bytes() {
        match byte {
            b'%' => out.extend_from_slice(b"%25"),
            b' ' => out.extend_from_slice(b"%20"),
            b'\n' => out.extend_from_slice(b"%0A"),
            b'\r' => out.extend_from_slice(b"%0D"),
            b'\t' => out.extend_from_slice(b"%09"),
            _ => out.push(byte),
        }
    }
}

/// The key `escape_into` wrote, or `None` for text it could not have written.
pub fn unescape(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'%' => out.push(match [bytes.next()?, bytes.next()?] {
                [b'2', b'5'] => b'%',
                [b'2', b'0'] => b' ',
                [b'0', b'A'] => b'\n',
                [b'0', b'D'] => b'\r',
                [b'0', b'9'] => b'\t',
                _ => return None,
            }),
            b' ' | b'\n' | b'\r' | b'\t' => return None,
            _ => out.push(byte),
        }
    }
    String::from_utf8(out).ok()
}
