//! The little of protobuf SABR needs, by hand: varints, length-delimited fields and fixed words, both ways.

/// A protobuf message being written: fields in the order they are put.
#[derive(Debug, Default, Clone)]
pub struct Writer {
    pub buf: Vec<u8>,
}

/// Appends `v` as a protobuf varint.
pub fn put_varint(buf: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        buf.push((v as u8) | 0x80);
        v >>= 7;
    }
    buf.push(v as u8);
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(&mut self, field: u32, wire: u8) {
        put_varint(&mut self.buf, (u64::from(field) << 3) | u64::from(wire));
    }

    /// An unsigned or non-negative integer, as `uint64`/`int64`/`int32`/`enum`/`bool` all write it.
    pub fn uint(&mut self, field: u32, v: u64) -> &mut Self {
        self.key(field, 0);
        put_varint(&mut self.buf, v);
        self
    }

    /// A signed `int32`/`int64`: negatives take ten bytes, as protobuf has it.
    pub fn int(&mut self, field: u32, v: i64) -> &mut Self {
        self.uint(field, v as u64)
    }

    pub fn bool(&mut self, field: u32, v: bool) -> &mut Self {
        self.uint(field, u64::from(v))
    }

    pub fn bytes(&mut self, field: u32, v: &[u8]) -> &mut Self {
        self.key(field, 2);
        put_varint(&mut self.buf, v.len() as u64);
        self.buf.extend_from_slice(v);
        self
    }

    pub fn str(&mut self, field: u32, v: &str) -> &mut Self {
        self.bytes(field, v.as_bytes())
    }

    /// A nested message.
    pub fn msg(&mut self, field: u32, m: &Writer) -> &mut Self {
        self.bytes(field, &m.buf)
    }

    pub fn float(&mut self, field: u32, v: f32) -> &mut Self {
        self.key(field, 5);
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn done(&self) -> Vec<u8> {
        self.buf.clone()
    }
}

/// One field's value as it came: lengths delimited are borrowed from the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

impl<'a> Value<'a> {
    pub fn uint(self) -> u64 {
        match self {
            Value::Varint(v) | Value::Fixed64(v) => v,
            Value::Fixed32(v) => u64::from(v),
            Value::Bytes(_) => 0,
        }
    }

    /// As an `int32`/`int64`: a negative was written as its 64 bit two's complement.
    pub fn int(self) -> i64 {
        self.uint() as i64
    }

    pub fn bytes(self) -> &'a [u8] {
        match self {
            Value::Bytes(b) => b,
            _ => &[],
        }
    }

    pub fn string(self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }

    /// The numbers of a `repeated` integer field, packed or not.
    pub fn ints(self) -> Vec<i64> {
        match self {
            Value::Bytes(mut b) => {
                let mut out = Vec::new();
                while let Some((v, n)) = varint(b) {
                    out.push(v as i64);
                    b = &b[n..];
                }
                out
            }
            v => vec![v.int()],
        }
    }
}

/// A protobuf varint at the front of `b`, and its length; none when it is cut short or overlong.
pub fn varint(b: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for (i, &byte) in b.iter().enumerate().take(10) {
        v |= u64::from(byte & 0x7f) << (7 * i);
        if byte < 0x80 {
            return Some((v, i + 1));
        }
    }
    None
}

/// The fields of a message in order, as (number, value); it stops at the first malformed byte.
#[derive(Debug, Clone)]
pub struct Fields<'a> {
    rest: &'a [u8],
    /// Set when the message ended mid-field.
    pub broken: bool,
}

pub fn fields(b: &[u8]) -> Fields<'_> {
    Fields { rest: b, broken: false }
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u32, Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let Some((key, n)) = varint(self.rest) else {
            self.broken = true;
            return None;
        };
        let b = &self.rest[n..];
        let field = (key >> 3) as u32;
        let (value, used) = match key & 7 {
            0 => varint(b).map(|(v, n)| (Value::Varint(v), n)),
            1 => b.get(..8).map(|w| (Value::Fixed64(u64::from_le_bytes(w.try_into().unwrap_or([0; 8]))), 8)),
            2 => varint(b).and_then(|(len, n)| {
                let end = n.checked_add(usize::try_from(len).ok()?)?;
                b.get(n..end).map(|v| (Value::Bytes(v), end))
            }),
            5 => b.get(..4).map(|w| (Value::Fixed32(u32::from_le_bytes(w.try_into().unwrap_or([0; 4]))), 4)),
            _ => None,
        }
        .unzip();
        match (value, used) {
            (Some(v), Some(used)) if field > 0 => {
                self.rest = &b[used..];
                Some((field, v))
            }
            _ => {
                self.broken = true;
                self.rest = &[];
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_round_trip_at_every_length() {
        for v in [0u64, 1, 127, 128, 300, 16_383, 16_384, u64::from(u32::MAX), u64::MAX] {
            let mut b = Vec::new();
            put_varint(&mut b, v);
            assert_eq!(varint(&b), Some((v, b.len())));
        }
        let mut b = Vec::new();
        put_varint(&mut b, 300);
        assert_eq!(b, [0xac, 0x02]);
        assert_eq!(varint(&[0x80, 0x80]), None);
    }

    #[test]
    fn a_message_reads_back_as_written() {
        let mut inner = Writer::new();
        inner.uint(1, 251).str(3, "xt");
        let mut m = Writer::new();
        m.uint(1, 7).int(2, -1).bytes(3, b"abc").msg(13, &inner).float(35, 1.0).bool(46, true);
        let got: Vec<_> = fields(&m.buf).collect();
        assert_eq!(got[0], (1, Value::Varint(7)));
        assert_eq!(got[1].1.int(), -1);
        assert_eq!(got[2], (3, Value::Bytes(b"abc")));
        let nested: Vec<_> = fields(got[3].1.bytes()).collect();
        assert_eq!(nested, [(1, Value::Varint(251)), (3, Value::Bytes(b"xt"))]);
        assert_eq!(got[4], (35, Value::Fixed32(1.0f32.to_bits())));
        assert_eq!(got[5], (46, Value::Varint(1)));
    }

    #[test]
    fn packed_and_loose_repeats_read_alike_and_a_cut_message_stops() {
        assert_eq!(Value::Bytes(&[1, 2, 0xac, 0x02]).ints(), [1, 2, 300]);
        assert_eq!(Value::Varint(5).ints(), [5]);
        let mut f = fields(&[0x1a, 0x05, b'a']);
        assert_eq!(f.next(), None);
        assert!(f.broken);
    }
}
