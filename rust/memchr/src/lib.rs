//! crates.io's memchr as far as UnigramDev's regress, libprisma's regex engine, calls it: `memchr`, `memchr2`,
//! `memchr3`, `memmem::find` and `memmem::Finder`, with the same answers and none of its `unsafe`. The searches are
//! nova-safe regress's (`regress/src/bytesearch.rs`): a byte by `position`, a sequence by its first byte, then the rest
//! compared.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

/// The index of the first `needle` in `haystack`.
pub fn memchr(needle: u8, haystack: &[u8]) -> Option<usize> {
    haystack.iter().position(|&b| b == needle)
}

/// The index of the first `needle1` or `needle2` in `haystack`.
pub fn memchr2(needle1: u8, needle2: u8, haystack: &[u8]) -> Option<usize> {
    haystack.iter().position(|&b| b == needle1 || b == needle2)
}

/// The index of the first `needle1`, `needle2` or `needle3` in `haystack`.
pub fn memchr3(needle1: u8, needle2: u8, needle3: u8, haystack: &[u8]) -> Option<usize> {
    haystack.iter().position(|&b| b == needle1 || b == needle2 || b == needle3)
}

pub mod memmem {
    use alloc::borrow::Cow;

    /// The index where `needle` first starts in `haystack`; an empty needle is found at 0.
    pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        let Some((&first, rest)) = needle.split_first() else {
            return Some(0);
        };
        let last = haystack.len().checked_sub(needle.len())?;
        let mut start = 0;
        while start <= last {
            let candidate = start + super::memchr(first, &haystack[start..=last])?;
            if &haystack[candidate + 1..candidate + needle.len()] == rest {
                return Some(candidate);
            }
            start = candidate + 1;
        }
        None
    }

    /// A needle kept for repeated searches, borrowed or owned.
    #[derive(Clone, Debug)]
    pub struct Finder<'n> {
        needle: Cow<'n, [u8]>,
    }

    impl<'n> Finder<'n> {
        pub fn new<B: ?Sized + AsRef<[u8]>>(needle: &'n B) -> Finder<'n> {
            Finder { needle: Cow::Borrowed(needle.as_ref()) }
        }

        pub fn into_owned(self) -> Finder<'static> {
            Finder { needle: Cow::Owned(self.needle.into_owned()) }
        }

        pub fn find(&self, haystack: &[u8]) -> Option<usize> {
            find(haystack, &self.needle)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::memmem::{Finder, find};
    use super::{memchr, memchr2, memchr3};

    #[test]
    fn bytes() {
        assert_eq!(memchr(b'a', b""), None);
        assert_eq!(memchr(b'a', b"xyz"), None);
        assert_eq!(memchr(b'a', b"xaya"), Some(1));
        assert_eq!(memchr(b'a', b"xyza"), Some(3));
        assert_eq!(memchr2(b'a', b'b', b"xyz"), None);
        assert_eq!(memchr2(b'a', b'b', b"xbya"), Some(1));
        assert_eq!(memchr2(b'a', b'b', b"xyzb"), Some(3));
        assert_eq!(memchr3(b'a', b'b', b'c', b""), None);
        assert_eq!(memchr3(b'a', b'b', b'c', b"xyz"), None);
        assert_eq!(memchr3(b'a', b'b', b'c', b"xycb"), Some(2));
        assert_eq!(memchr3(b'a', b'b', b'c', b"xyzc"), Some(3));
    }

    #[test]
    fn sequences() {
        assert_eq!(find(b"", b""), Some(0));
        assert_eq!(find(b"abc", b""), Some(0));
        assert_eq!(find(b"", b"a"), None);
        assert_eq!(find(b"ab", b"abc"), None);
        assert_eq!(find(b"abcabd", b"abe"), None);
        assert_eq!(find(b"abc", b"abc"), Some(0));
        assert_eq!(find(b"xxabc", b"abc"), Some(2));
        assert_eq!(find(b"xxab", b"abc"), None);
        assert_eq!(find(b"aaab", b"aab"), Some(1));
        assert_eq!(find(b"abababc", b"ababc"), Some(2));
        assert_eq!(find(b"abcabc", b"bc"), Some(1));
    }

    #[test]
    fn finder() {
        let needle = alloc::vec![b'a', b'b'];
        let borrowed = Finder::new(&needle);
        let owned = borrowed.clone().into_owned();
        drop(needle);
        assert_eq!(owned.find(b"xaab"), Some(2));
        assert_eq!(owned.clone().find(b"xyz"), None);
        assert_eq!(Finder::new(b"").find(b"xyz"), Some(0));
        assert_eq!(Finder::new("yz").find(b"xyz"), Some(1));
    }
}
