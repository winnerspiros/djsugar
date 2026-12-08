//! `Date`, in UTC: mapping scripts only measure intervals with it.

use std::rc::Rc;

use crate::value::*;

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

/// Days from 1970-01-01 to a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Year, month (0-11), day, hours, minutes, seconds, ms, weekday.
fn civil(t: f64) -> [f64; 8] {
    let ms = t.rem_euclid(1000.0);
    let secs = (t / 1000.0).floor() as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let wd = (days + 4).rem_euclid(7);
    [y as f64, (m - 1) as f64, d as f64, (rem / 3600) as f64, (rem / 60 % 60) as f64, (rem % 60) as f64, ms, wd as f64]
}

fn time(rt: &Rt, this: &Value) -> R<f64> {
    match this.as_obj().and_then(|o| o.props.borrow().get("\0time").cloned()) {
        Some(Prop::Method(Value::Num(t))) => Ok(t),
        _ => rt.type_error("not a Date"),
    }
}

fn method(rt: &Rt, o: &Rc<Obj>, name: &str, f: impl Fn(&Rt, &Value, &[Value]) -> R<Value> + 'static) {
    let v = rt.native(name, f);
    o.props.borrow_mut().set(&name.into(), Prop::Method(v));
}

/// The time an ISO 8601 date stands for, as `Date.parse` reads it: `YYYY`, `-MM`, `-DD`, `THH:mm`, `:ss`, `.sss`
/// and `Z` or `±HH:mm`, each optional after the year. A date alone is UTC, and so is a time with no zone, since
/// this engine's local time is UTC. NaN for anything else.
fn parse(text: &str) -> f64 {
    let b = text.trim().as_bytes();
    let mut at = 0;
    let digits = |n: usize, at: &mut usize| -> Option<i64> {
        let d = b.get(*at..*at + n)?;
        if !d.iter().all(u8::is_ascii_digit) {
            return None;
        }
        *at += n;
        Some(d.iter().fold(0, |v, &c| v * 10 + i64::from(c - b'0')))
    };
    let mut part = || -> Option<f64> {
        let year = match b.first()? {
            b'+' | b'-' => {
                let minus = b[0] == b'-';
                at = 1;
                let y = digits(6, &mut at)?;
                if minus {
                    -y
                } else {
                    y
                }
            }
            _ => digits(4, &mut at)?,
        };
        let next = |sep: u8, at: &mut usize, d: i64| -> Option<i64> {
            if b.get(*at) == Some(&sep) {
                *at += 1;
                digits(2, at)
            } else {
                Some(d)
            }
        };
        let month = next(b'-', &mut at, 1)?;
        let day = next(b'-', &mut at, 1)?;
        let (mut h, mut mi, mut sec, mut ms) = (0, 0, 0, 0);
        if matches!(b.get(at), Some(b'T' | b't' | b' ')) {
            at += 1;
            h = digits(2, &mut at)?;
            if b.get(at) != Some(&b':') {
                return None;
            }
            at += 1;
            mi = digits(2, &mut at)?;
            sec = next(b':', &mut at, 0)?;
            if b.get(at) == Some(&b'.') {
                at += 1;
                let from = at;
                while b.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                let frac = &b[from..at];
                if frac.is_empty() {
                    return None;
                }
                ms = frac.iter().take(3).fold(0, |v, &c| v * 10 + i64::from(c - b'0'))
                    * [100, 10, 1][frac.len().min(3) - 1];
            }
        }
        let zone = match b.get(at) {
            None => 0,
            Some(b'Z' | b'z') => {
                at += 1;
                0
            }
            Some(&sign @ (b'+' | b'-')) => {
                at += 1;
                let zh = digits(2, &mut at)?;
                if b.get(at) == Some(&b':') {
                    at += 1;
                }
                let zm = digits(2, &mut at)?;
                let off = (zh * 60 + zm) * 60_000;
                if sign == b'+' {
                    off
                } else {
                    -off
                }
            }
            Some(_) => return None,
        };
        let fits = at == b.len()
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && (h < 24 || (h == 24 && mi == 0 && sec == 0 && ms == 0))
            && mi < 60
            && sec < 60;
        if !fits {
            return None;
        }
        let days = days_from_civil(year, month, day);
        Some((days * 86_400_000 + h * 3_600_000 + mi * 60_000 + sec * 1000 + ms - zone) as f64)
    };
    part().unwrap_or(f64::NAN)
}

pub fn install(rt: &Rt) {
    let proto = Obj::new(Some(rt.object_proto.clone()), Kind::Plain);
    let ctor = rt.native("Date", |rt, this, a| {
        let t = match a {
            [] => now_ms(),
            [Value::Str(text)] => parse(text),
            [v] => rt.to_num(v)?,
            _ => {
                let n: Vec<f64> = a.iter().map(|v| rt.to_num(v)).collect::<R<_>>()?;
                let g = |i: usize, d: f64| n.get(i).copied().unwrap_or(d);
                let y = g(0, 1970.0) as i64 + g(1, 0.0).div_euclid(12.0) as i64;
                let m = g(1, 0.0).rem_euclid(12.0) as i64 + 1;
                days_from_civil(y, m, 1) as f64 * 86400000.0
                    + (g(2, 1.0) - 1.0) * 86400000.0
                    + g(3, 0.0) * 3600000.0
                    + g(4, 0.0) * 60000.0
                    + g(5, 0.0) * 1000.0
                    + g(6, 0.0)
            }
        };
        match this {
            Value::Obj(o) if !Rc::ptr_eq(o, &rt.global) => {
                o.props.borrow_mut().set(&"\0time".into(), Prop::Method(Value::Num(t)));
                Ok(this.clone())
            }
            _ => Ok(Value::Str(crate::number_to_string(now_ms()).into())),
        }
    });
    let co = ctor.as_obj().unwrap();
    co.props.borrow_mut().set(&rt.prototype, Prop::Method(Value::Obj(proto.clone())));
    proto.props.borrow_mut().set(&rt.constructor, Prop::Method(ctor.clone()));
    method(rt, co, "now", |_, _, _| Ok(Value::Num(now_ms())));
    method(rt, co, "parse", |rt, _, a| Ok(Value::Num(parse(&rt.to_str(a.first().unwrap_or(&Value::Undefined))?))));
    method(rt, &proto, "getTime", |rt, this, _| time(rt, this).map(Value::Num));
    method(rt, &proto, "valueOf", |rt, this, _| time(rt, this).map(Value::Num));
    for (i, names) in [
        ["getFullYear", "getUTCFullYear"],
        ["getMonth", "getUTCMonth"],
        ["getDate", "getUTCDate"],
        ["getHours", "getUTCHours"],
        ["getMinutes", "getUTCMinutes"],
        ["getSeconds", "getUTCSeconds"],
        ["getMilliseconds", "getUTCMilliseconds"],
        ["getDay", "getUTCDay"],
    ]
    .into_iter()
    .enumerate()
    {
        for n in names {
            method(rt, &proto, n, move |rt, this, _| {
                let t = time(rt, this)?;
                Ok(Value::Num(if t.is_nan() { f64::NAN } else { civil(t)[i] }))
            });
        }
    }
    method(rt, &proto, "getTimezoneOffset", |_, _, _| Ok(Value::Num(0.0)));
    method(rt, &proto, "toISOString", |rt, this, _| {
        let c = civil(time(rt, this)?);
        Ok(Value::Str(
            format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", c[0], c[1] + 1.0, c[2], c[3], c[4], c[5], c[6])
                .into(),
        ))
    });
    method(rt, &proto, "toString", |rt, this, _| {
        let iso = rt.get(this, "toISOString")?;
        rt.call(&iso, this.clone(), &[])
    });
    rt.global.props.borrow_mut().set(&"Date".into(), Prop::Method(ctor));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_dates_read_with_their_zone() {
        assert_eq!(parse("1969-12-31T17:00:20.000-07:00"), 20_000.0);
        assert_eq!(parse("1970-01-01"), 0.0);
        assert_eq!(parse("2020-02-29T12:34:56.789Z"), 1_582_979_696_789.0);
        assert_eq!(parse("2020-02-29T12:34+01:30"), 1_582_974_240_000.0);
        assert_eq!(parse("2020-06"), 1_590_969_600_000.0);
        assert_eq!(parse("+002020-01-01T00:00:00Z"), 1_577_836_800_000.0);
        for bad in ["", "2020-13-01", "2020-01-01T25:00", "20-01-01", "2020-01-01X", "yesterday", "2020-01-01T10"] {
            assert!(parse(bad).is_nan(), "{bad}");
        }
    }

    #[test]
    fn civil_round_trip() {
        let t = days_from_civil(2026, 11, 16) as f64 * 86400000.0 + 3723004.0;
        assert_eq!(civil(t), [2026.0, 10.0, 16.0, 1.0, 2.0, 3.0, 4.0, 1.0]);
        assert_eq!(civil(0.0)[..3], [1970.0, 0.0, 1.0]);
    }
}
