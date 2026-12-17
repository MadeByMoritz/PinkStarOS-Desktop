// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shell glob matching as used by shared-mime-info patterns.

/// Matches `name` against an `fnmatch`-style pattern with `*`, `?` and
/// bracket expressions (`[abc]`, `[a-z]`, `[!x]`). No special treatment of
/// `/` or leading dots: MIME patterns only ever see a file name.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    // MIME patterns and most file names are ASCII; matching their bytes
    // directly avoids two allocations per call, which matters when a
    // directory of 100k files is checked against every pattern.
    if pattern.is_ascii() && name.is_ascii() {
        return match_units(pattern.as_bytes(), name.as_bytes());
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    match_units(&p, &n)
}

trait Unit: Copy + PartialEq + PartialOrd {
    fn ch(self) -> char;
}

impl Unit for u8 {
    fn ch(self) -> char {
        char::from(self)
    }
}

impl Unit for char {
    fn ch(self) -> char {
        self
    }
}

fn match_units<T: Unit>(p: &[T], n: &[T]) -> bool {
    // Iterative matcher with single-star backtracking: linear in practice
    // and immune to the exponential blowup of naive recursion.
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() {
            match p[pi].ch() {
                '*' => {
                    star = Some((pi, ni));
                    pi += 1;
                    continue;
                }
                '?' => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                '[' => {
                    if let Some((matched, next)) = match_class(p, pi, n[ni]) {
                        if matched {
                            pi = next;
                            ni += 1;
                            continue;
                        }
                    } else if n[ni].ch() == '[' {
                        // An unterminated bracket is a literal character.
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
                '\\' if pi + 1 < p.len() => {
                    if p[pi + 1] == n[ni] {
                        pi += 2;
                        ni += 1;
                        continue;
                    }
                }
                c => {
                    if c == n[ni].ch() {
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
            }
        }
        match star {
            Some((sp, sn)) => {
                pi = sp + 1;
                ni = sn + 1;
                star = Some((sp, sn + 1));
            }
            None => return false,
        }
    }
    p[pi..].iter().all(|c| c.ch() == '*')
}

/// Matches one character against the bracket expression starting at
/// `p[start] == '['`. Returns the result and the index after `]`, or `None`
/// if the bracket is not terminated.
fn match_class<T: Unit>(p: &[T], start: usize, c: T) -> Option<(bool, usize)> {
    let c = c.ch();
    let mut i = start + 1;
    let negate = matches!(p.get(i).map(|u| u.ch()), Some('!' | '^'));
    if negate {
        i += 1;
    }
    let mut matched = false;
    let mut first = true;
    loop {
        let ch = p.get(i)?.ch();
        if ch == ']' && !first {
            return Some((matched != negate, i + 1));
        }
        first = false;
        if p.get(i + 1).map(|u| u.ch()) == Some('-') && p.get(i + 2).is_some_and(|e| e.ch() != ']')
        {
            let end = p[i + 2].ch();
            if ch <= c && c <= end {
                matched = true;
            }
            i += 3;
        } else {
            if ch == c {
                matched = true;
            }
            i += 1;
        }
    }
}

/// True if the pattern contains wildcard characters.
pub fn has_wildcards(pattern: &str) -> bool {
    pattern.contains(['*', '?', '['])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        assert!(glob_match("*.txt", "a.txt"));
        assert!(!glob_match("*.txt", "a.txt.bak"));
        assert!(glob_match("README*", "README.md"));
        assert!(glob_match("*.[ch]", "x.h"));
        assert!(!glob_match("*.[ch]", "x.o"));
        assert!(glob_match("*.[!o]", "x.c"));
        assert!(glob_match("[a-c]?", "bz"));
        assert!(!glob_match("[a-c]?", "dz"));
        assert!(glob_match("*", ""));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("x[", "x["));
        assert!(glob_match("[]]", "]"));
        assert!(glob_match(&"*a".repeat(20), &"a".repeat(40)));
        assert!(!glob_match(&"*a".repeat(20), &"ab".repeat(10)));
        assert!(glob_match("*.jpg", "größe.jpg"));
        assert!(glob_match("gr??e.*", "größe.txt"));
    }
}
