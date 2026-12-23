//! Just enough CBOR to read what an authenticator sends: whole numbers, bytes, texts, lists and maps,
//! each with its length up front, as CTAP2 demands.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    Text(&'a str),
    List(Vec<Self>),
    Map(Vec<(Self, Self)>),
    /// True, false, nothing.
    Simple(u8),
}

const DEEPEST: usize = 8;

/// Reads one item and returns what comes after it.
pub fn read(input: &[u8]) -> Option<(Item<'_>, &[u8])> {
    nested(input, DEEPEST)
}

fn nested(input: &[u8], depth: usize) -> Option<(Item<'_>, &[u8])> {
    let depth = depth.checked_sub(1)?;
    let (first, rest) = input.split_first()?;
    let (kind, short) = (first >> 5, first & 31);
    let (size, rest) = match short {
        0..=23 => (u64::from(short), rest),
        24..=27 => {
            let (bytes, rest) = rest.split_at_checked(1 << (short - 24))?;
            let n = bytes.iter().fold(0, |n, b| n << 8 | u64::from(*b));
            (n, rest)
        }
        _ => return None,
    };
    if kind == 7 {
        return (20..=22)
            .contains(&short)
            .then_some((Item::Simple(short), rest));
    }
    let whole = i64::try_from(size).ok()?;
    if kind < 2 {
        let n = if kind == 0 { whole } else { -1 - whole };
        return Some((Item::Int(n), rest));
    }
    let size = usize::try_from(size).ok()?;
    if kind < 4 {
        let (bytes, rest) = rest.split_at_checked(size)?;
        let item = if kind == 2 {
            Item::Bytes(bytes)
        } else {
            Item::Text(std::str::from_utf8(bytes).ok()?)
        };
        return Some((item, rest));
    }
    // Each entry takes at least a byte, so a made-up size reserves nothing.
    if kind > 5 || size > rest.len() {
        return None;
    }
    let mut rest = rest;
    let mut next = || {
        let (item, after) = nested(rest, depth)?;
        rest = after;
        Some(item)
    };
    let item = if kind == 4 {
        Item::List((0..size).map(|_| next()).collect::<Option<_>>()?)
    } else {
        Item::Map(
            (0..size)
                .map(|_| Some((next()?, next()?)))
                .collect::<Option<_>>()?,
        )
    };
    Some((item, rest))
}

impl<'a> Item<'a> {
    pub fn get(&self, key: &Item<'_>) -> Option<&Self> {
        let Self::Map(all) = self else { return None };
        all.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub const fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Self::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub const fn int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_authenticators_send() {
        // {1: 2, 3: -7, "fmt": "none", "s": {}, "b": h'0102', "l": [true, 500]}
        let bytes = b"\xa6\x01\x02\x03\x26\x63fmt\x64none\x61s\xa0\x61b\x42\x01\x02\x61l\x82\xf5\x19\x01\xf4after";
        let (item, rest) = read(bytes).unwrap();
        assert_eq!(rest, b"after");
        assert_eq!(item.get(&Item::Int(3)), Some(&Item::Int(-7)));
        assert_eq!(item.get(&Item::Text("fmt")), Some(&Item::Text("none")));
        assert_eq!(
            item.get(&Item::Text("b")).unwrap().bytes(),
            Some(&[1, 2][..])
        );
        assert_eq!(
            item.get(&Item::Text("l")),
            Some(&Item::List(vec![Item::Simple(21), Item::Int(500)]))
        );
        assert_eq!(item.get(&Item::Text("nope")), None);
    }

    #[test]
    fn nonsense_is_refused_and_never_panics() {
        for bad in [
            &b""[..],
            b"\xa1",
            b"\x42\x01",
            b"\x5f\x41\x01\xff",
            b"\xfb\x00",
            b"\xbb\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\x9b\x00\x00\x00\xff\xff\xff\xff\xff\x01",
            b"\x1b\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\x61\xff",
            &[0x81; 5000],
        ] {
            assert_eq!(read(bad), None, "{:?}", &bad[..bad.len().min(12)]);
        }
        let mut dice = fastrand::Rng::with_seed(1);
        for _ in 0..20_000 {
            let n = dice.usize(..60);
            let noise: Vec<u8> = std::iter::repeat_with(|| dice.u8(..)).take(n).collect();
            read(&noise);
        }
    }
}
