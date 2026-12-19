//! Short lines of figures written on the stack, so a deck's clocks and rates cost no allocation per frame.

use std::fmt::Write;

/// Up to 64 bytes of text; what does not fit is dropped.
pub(crate) struct Short {
    buf: [u8; 64],
    len: usize,
}

impl Write for Short {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for c in s.chars() {
            let Some(to) = self.buf.get_mut(self.len..self.len + c.len_utf8()) else { return Ok(()) };
            c.encode_utf8(to);
            self.len += c.len_utf8();
        }
        Ok(())
    }
}

impl std::ops::Deref for Short {
    type Target = str;
    fn deref(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

/// `args` written out, as `format!` would but on the stack.
pub(crate) fn short(args: std::fmt::Arguments) -> Short {
    let mut s = Short { buf: [0; 64], len: 0 };
    let _ = s.write_fmt(args);
    s
}

/// Minutes and seconds to a tenth, after `sign`.
pub(crate) fn clock(sign: &str, secs: f64) -> Short {
    let t = secs.max(0.0);
    short(format_args!("{sign}{:02}:{:04.1}", (t / 60.0) as u32, t % 60.0))
}

/// Whole minutes and seconds, after `sign`.
pub(crate) fn mmss(sign: &str, secs: f64) -> Short {
    let t = secs.max(0.0) as u32;
    short(format_args!("{sign}{}:{:02}", t / 60, t % 60))
}

#[cfg(test)]
mod tests {
    #[test]
    fn short_lines_read_as_format_would_write_them() {
        assert_eq!(&*super::clock("-", 75.25), format!("-{:02}:{:04.1}", 1, 15.25));
        assert_eq!(&*super::mmss("-", 3599.9), "-59:59");
        assert_eq!(&*super::short(format_args!("{:+.1}%", 1.25)), "+1.2%");
        assert_eq!(super::short(format_args!("{}", "x".repeat(100))).len(), 64);
    }
}
