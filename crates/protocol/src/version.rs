//! Which of two package versions is newer, by the rules of each package manager.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Deb,
    Rpm,
    Apk,
}

impl Scheme {
    pub fn compare(self, a: &str, b: &str) -> Ordering {
        match self {
            Self::Deb => deb(a, b),
            Self::Rpm => rpm(a, b),
            Self::Apk => apk(a, b),
        }
    }
}

/// Numbers of any length, without parsing them.
fn number(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn take(s: &str, wanted: impl Fn(u8) -> bool) -> (&str, &str) {
    s.split_at(s.bytes().position(|b| !wanted(b)).unwrap_or(s.len()))
}

/// `epoch:rest`; without an epoch it is 0.
fn epoch(s: &str) -> (&str, &str) {
    s.split_once(':').unwrap_or(("0", s))
}

fn deb(a: &str, b: &str) -> Ordering {
    let ((ea, a), (eb, b)) = (epoch(a), epoch(b));
    let split = |s| str::rsplit_once(s, '-').unwrap_or((s, ""));
    let ((ua, ra), (ub, rb)) = (split(a), split(b));
    number(ea, eb)
        .then_with(|| deb_part(ua, ub))
        .then_with(|| deb_part(ra, rb))
}

fn deb_part(mut a: &str, mut b: &str) -> Ordering {
    // `~` sorts before the end, letters before everything else.
    let rank = |s: &str| match s.bytes().next() {
        None => 0,
        Some(b'~') => -1,
        Some(c) if c.is_ascii_digit() => 0,
        Some(c) if c.is_ascii_alphabetic() => i32::from(c),
        Some(c) => i32::from(c) + 256,
    };
    let skip = |s: &mut &str| {
        let mut rest = s.chars();
        if !s.starts_with(|c: char| c.is_ascii_digit()) {
            rest.next();
        }
        *s = rest.as_str();
    };
    let text = |s: &str| !s.is_empty() && !s.starts_with(|c: char| c.is_ascii_digit());
    while !a.is_empty() || !b.is_empty() {
        while text(a) || text(b) {
            match rank(a).cmp(&rank(b)) {
                Ordering::Equal => (skip(&mut a), skip(&mut b)),
                other => return other,
            };
        }
        let ((na, ra), (nb, rb)) = (
            take(a, |c| c.is_ascii_digit()),
            take(b, |c| c.is_ascii_digit()),
        );
        match number(na, nb) {
            Ordering::Equal => (a, b) = (ra, rb),
            other => return other,
        }
    }
    Ordering::Equal
}

/// `[epoch:]version[-release]`. When one side does not know its epoch, or has no
/// release, that part does not count.
fn rpm(a: &str, b: &str) -> Ordering {
    let epochs = match (a.split_once(':'), b.split_once(':')) {
        (Some((a, _)), Some((b, _))) => number(a, b),
        _ => Ordering::Equal,
    };
    let (a, b) = (epoch(a).1, epoch(b).1);
    let split = |s| str::split_once(s, '-').unwrap_or((s, ""));
    let ((va, ra), (vb, rb)) = (split(a), split(b));
    epochs.then_with(|| rpm_part(va, vb)).then_with(|| {
        if ra.is_empty() || rb.is_empty() {
            return Ordering::Equal;
        }
        rpm_part(ra, rb)
    })
}

fn rpm_part(mut a: &str, mut b: &str) -> Ordering {
    let separator = |c: char| !c.is_ascii_alphanumeric() && c != '~' && c != '^';
    loop {
        (a, b) = (
            a.trim_start_matches(separator),
            b.trim_start_matches(separator),
        );
        // `~` is older than the end, `^` newer than the end but older than anything else.
        for (mark, alone) in [('~', Ordering::Less), ('^', Ordering::Greater)] {
            match (a.strip_prefix(mark), b.strip_prefix(mark)) {
                (Some(x), Some(y)) => {
                    (a, b) = (x, y);
                    break;
                }
                (Some(_), None) if mark == '^' && !b.is_empty() => return Ordering::Less,
                (None, Some(_)) if mark == '^' && !a.is_empty() => return Ordering::Greater,
                (Some(_), None) => return alone,
                (None, Some(_)) => return alone.reverse(),
                (None, None) => continue,
            }
        }
        if a.starts_with(['~', '^']) || b.starts_with(['~', '^']) {
            continue;
        }
        match (a.is_empty(), b.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) if b.starts_with(|c: char| c.is_ascii_alphanumeric()) => {
                return Ordering::Less;
            }
            (false, true) if a.starts_with(|c: char| c.is_ascii_alphanumeric()) => {
                return Ordering::Greater;
            }
            _ => {}
        }
        let digits = a.starts_with(|c: char| c.is_ascii_digit());
        if digits != b.starts_with(|c: char| c.is_ascii_digit()) {
            // A number is newer than letters.
            return if digits {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        let kind = |c: u8| {
            if digits {
                c.is_ascii_digit()
            } else {
                c.is_ascii_alphabetic()
            }
        };
        let ((x, ra), (y, rb)) = (take(a, kind), take(b, kind));
        if x.is_empty() || y.is_empty() {
            // Only separators and other odd text is left.
            return a.cmp(b);
        }
        let order = if digits { number(x, y) } else { x.cmp(y) };
        if order != Ordering::Equal {
            return order;
        }
        (a, b) = (ra, rb);
    }
}

/// `1.2.3a_rc1_p2-r4`
fn apk(a: &str, b: &str) -> Ordering {
    let split = |s| str::rsplit_once(s, "-r").unwrap_or((s, "0"));
    let ((a, ra), (b, rb)) = (split(a), split(b));
    let mut pa = a.split('_');
    let mut pb = b.split('_');
    let numbers = apk_numbers(pa.next().unwrap_or(""), pb.next().unwrap_or(""));
    if numbers != Ordering::Equal {
        return numbers;
    }
    let suffix = |s: Option<&str>| {
        let (name, n) = take(s.unwrap_or(""), |c| c.is_ascii_alphabetic());
        let order = [
            "alpha", "beta", "pre", "rc", "", "cvs", "svn", "git", "hg", "p",
        ];
        let rank = order.iter().position(|o| *o == name).unwrap_or(4);
        (rank, n.to_string())
    };
    loop {
        let (x, y) = (pa.next(), pb.next());
        if x.is_none() && y.is_none() {
            return number(ra, rb);
        }
        let ((rx, nx), (ry, ny)) = (suffix(x), suffix(y));
        let order = rx.cmp(&ry).then_with(|| number(&nx, &ny));
        if order != Ordering::Equal {
            return order;
        }
    }
}

fn apk_numbers(a: &str, b: &str) -> Ordering {
    let mut pa = a.split('.');
    let mut pb = b.split('.');
    let mut first = true;
    loop {
        let (x, y) = match (pa.next(), pb.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => (x, y),
        };
        let ((nx, lx), (ny, ly)) = (
            take(x, |c| c.is_ascii_digit()),
            take(y, |c| c.is_ascii_digit()),
        );
        // After the first, a leading zero makes it a fraction: 1.05 is older than 1.1.
        let order = if !first && (nx.starts_with('0') || ny.starts_with('0')) {
            nx.cmp(ny)
        } else {
            number(nx, ny)
        };
        // One more number beats a letter: 1.1a is older than 1.1.1.
        let more = |letter: &str, rest: &std::str::Split<char>| {
            letter.is_empty() && rest.clone().next().is_some()
        };
        let order = order.then_with(|| match (more(lx, &pa), more(ly, &pb)) {
            (true, false) if !ly.is_empty() => Ordering::Greater,
            (false, true) if !lx.is_empty() => Ordering::Less,
            _ => lx.cmp(ly),
        });
        if order != Ordering::Equal {
            return order;
        }
        first = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordered(scheme: Scheme, versions: &[&str]) {
        for (i, a) in versions.iter().enumerate() {
            for (j, b) in versions.iter().enumerate() {
                assert_eq!(scheme.compare(a, b), i.cmp(&j), "{a} and {b}");
            }
        }
    }

    #[test]
    fn debian() {
        ordered(
            Scheme::Deb,
            &[
                "1.0~rc1-1",
                "1.0-1~deb12u1",
                "1.0-1",
                "1.0-1+deb12u1",
                "1.0-1+deb12u2",
                "1.0-1+deb12u10",
                "1.0-2",
                "1.0a-1",
                "1.0+dfsg-1",
                "1.10-1",
                "1:0.1-1",
            ],
        );
        assert_eq!(deb("1.0", "0:1.0"), Ordering::Equal);
        assert_eq!(deb("6.8.0-45.45", "6.8.0-9.9"), Ordering::Greater);
    }

    #[test]
    fn red_hat() {
        ordered(
            Scheme::Rpm,
            &[
                "0:1.0~rc1-1.el9",
                "0:1.0-1.el9",
                "0:1.0-1.el9_4",
                "0:1.0-1.el9_4.1",
                "0:1.0-2.el9",
                "0:1.0^git1-1.el9",
                "0:1.0.1-1.el9",
                "0:1.10-1.el9",
                "1:0.5-1.el9",
            ],
        );
        assert_eq!(rpm("3.0.7-1.el9", "1:3.0.7-1.el9"), Ordering::Equal);
        assert_eq!(rpm("3.0.7-1.el9", "1:3.0.8-1.el9"), Ordering::Less);
        assert_eq!(rpm("1.0", "1.0-5"), Ordering::Equal);
    }

    #[test]
    fn alpine() {
        ordered(
            Scheme::Apk,
            &[
                "1.05-r0",
                "1.1_alpha1-r0",
                "1.1_rc2-r0",
                "1.1-r0",
                "1.1-r1",
                "1.1-r10",
                "1.1_git20240101-r0",
                "1.1_p1-r0",
                "1.1a-r0",
                "1.1.1-r0",
                "1.2-r0",
                "3.3.2-r0",
            ],
        );
    }

    /// Comes from other machines: whatever it is, it must end and not panic.
    #[test]
    fn nonsense() {
        let odd = [
            "", "-", ":", "~", "^", "~~", "^~", "~^1", "é", "1é", "1:é-é", "_", "-r", "1_-r",
            "...", "a^b~c", "!", "1!2",
        ];
        for scheme in [Scheme::Deb, Scheme::Rpm, Scheme::Apk] {
            for a in odd {
                assert_eq!(scheme.compare(a, a), Ordering::Equal, "{a}");
                for b in odd {
                    let (ab, ba) = (scheme.compare(a, b), scheme.compare(b, a));
                    assert_eq!(ab, ba.reverse(), "{scheme:?} {a} {b}");
                }
            }
        }
    }
}
