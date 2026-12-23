//! A small regular expression matcher for `str.match`. It gives up instead of taking for ever.

#[derive(Debug, Clone)]
enum Part {
    One(Set),
    Start,
    End,
    Edge,
    Group(Vec<Vec<Item>>),
}

#[derive(Debug, Clone)]
struct Item {
    part: Part,
    least: usize,
    most: usize,
    greedy: bool,
}

#[derive(Debug, Clone)]
struct Set {
    not: bool,
    ranges: Vec<(char, char)>,
}

impl Set {
    fn has(&self, c: char) -> bool {
        self.ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) != self.not
    }
}

const WORD: [(char, char); 4] = [('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];
const SPACE: [(char, char); 2] = [(' ', ' '), ('\t', '\r')];

/// The first match, or nothing.
pub fn find(pattern: &str, text: &str) -> Option<String> {
    let pattern: Vec<char> = pattern.chars().collect();
    let mut at = 0;
    let any = alternatives(&pattern, &mut at, 0)?;
    if at < pattern.len() {
        return None;
    }
    let text: Vec<char> = text.chars().collect();
    let mut fuel = 200_000;
    for from in 0..=text.len() {
        for way in &any {
            let mut end = None;
            if run(way, &text, from, &mut fuel, &mut |to, _| {
                end = Some(to);
                true
            }) {
                return end.map(|to| text[from..to].iter().collect());
            }
        }
    }
    None
}

fn alternatives(p: &[char], at: &mut usize, depth: usize) -> Option<Vec<Vec<Item>>> {
    if depth > 20 {
        return None;
    }
    let mut ways = vec![Vec::new()];
    while let Some(&c) = p.get(*at) {
        *at += 1;
        let part = match c {
            ')' => {
                *at -= 1;
                break;
            }
            '|' => {
                ways.push(Vec::new());
                continue;
            }
            '(' => {
                if p.get(*at) == Some(&'?') {
                    if p.get(*at + 1) != Some(&':') {
                        return None;
                    }
                    *at += 2;
                }
                let inner = alternatives(p, at, depth + 1)?;
                if p.get(*at) != Some(&')') {
                    return None;
                }
                *at += 1;
                Part::Group(inner)
            }
            '^' => Part::Start,
            '$' => Part::End,
            '.' => Part::One(Set {
                not: true,
                ranges: vec![('\n', '\n')],
            }),
            '[' => Part::One(class(p, at)?),
            '\\' => {
                let c = *p.get(*at)?;
                *at += 1;
                if c == 'b' {
                    Part::Edge
                } else {
                    Part::One(escape(c))
                }
            }
            c => Part::One(Set {
                not: false,
                ranges: vec![(c, c)],
            }),
        };
        let (least, most) = match p.get(*at) {
            Some('*') => (0, usize::MAX),
            Some('+') => (1, usize::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                let end = p[*at..].iter().position(|c| *c == '}')? + *at;
                let inner: String = p[*at + 1..end].iter().collect();
                *at = end;
                match inner.split_once(',') {
                    None => {
                        let n = inner.parse().ok()?;
                        (n, n)
                    }
                    Some((a, "")) => (a.parse().ok()?, usize::MAX),
                    Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
                }
            }
            _ => {
                ways.last_mut()?.push(Item {
                    part,
                    least: 1,
                    most: 1,
                    greedy: true,
                });
                continue;
            }
        };
        *at += 1;
        let greedy = p.get(*at) != Some(&'?');
        *at += usize::from(!greedy);
        ways.last_mut()?.push(Item {
            part,
            least,
            most,
            greedy,
        });
    }
    Some(ways)
}

fn escape(c: char) -> Set {
    let (not, ranges) = match c {
        'd' => (false, vec![('0', '9')]),
        'D' => (true, vec![('0', '9')]),
        'w' => (false, WORD.to_vec()),
        'W' => (true, WORD.to_vec()),
        's' => (false, SPACE.to_vec()),
        'S' => (true, SPACE.to_vec()),
        'n' => (false, vec![('\n', '\n')]),
        't' => (false, vec![('\t', '\t')]),
        c => (false, vec![(c, c)]),
    };
    Set { not, ranges }
}

fn class(p: &[char], at: &mut usize) -> Option<Set> {
    let not = p.get(*at) == Some(&'^');
    *at += usize::from(not);
    let mut ranges = Vec::new();
    let first = *at;
    loop {
        let c = *p.get(*at)?;
        *at += 1;
        match c {
            ']' if *at > first + 1 => return Some(Set { not, ranges }),
            '\\' => {
                let c = *p.get(*at)?;
                *at += 1;
                let set = escape(c);
                if set.not {
                    return None;
                }
                ranges.extend(set.ranges);
            }
            c if p.get(*at) == Some(&'-') && p.get(*at + 1).is_some_and(|c| *c != ']') => {
                ranges.push((c, p[*at + 1]));
                *at += 2;
            }
            c => ranges.push((c, c)),
        }
    }
}

type Then<'a> = &'a mut dyn FnMut(usize, &mut u32) -> bool;

fn run(items: &[Item], text: &[char], at: usize, fuel: &mut u32, then: Then<'_>) -> bool {
    let Some((item, rest)) = items.split_first() else {
        return then(at, fuel);
    };
    repeat(item, rest, text, at, 0, fuel, then)
}

fn repeat(
    item: &Item,
    rest: &[Item],
    text: &[char],
    at: usize,
    done: usize,
    fuel: &mut u32,
    then: Then<'_>,
) -> bool {
    if *fuel == 0 || done > 5000 {
        return false;
    }
    *fuel -= 1;
    let more = |fuel: &mut u32, then: Then<'_>| {
        done < item.most
            && once(&item.part, text, at, fuel, &mut |to, fuel| {
                // Matching nothing again and again leads nowhere.
                (to > at || done < item.least) && repeat(item, rest, text, to, done + 1, fuel, then)
            })
    };
    if done < item.least {
        return more(fuel, then);
    }
    // The same two attempts, in another order.
    #[expect(clippy::if_same_then_else)]
    if item.greedy {
        more(fuel, then) || run(rest, text, at, fuel, then)
    } else {
        run(rest, text, at, fuel, then) || more(fuel, then)
    }
}

fn once(part: &Part, text: &[char], at: usize, fuel: &mut u32, then: Then<'_>) -> bool {
    let is_word = |i: Option<usize>| {
        i.and_then(|i| text.get(i))
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    };
    match part {
        Part::One(set) => text.get(at).is_some_and(|c| set.has(*c)) && then(at + 1, fuel),
        Part::Start => at == 0 && then(at, fuel),
        Part::End => at == text.len() && then(at, fuel),
        Part::Edge => is_word(at.checked_sub(1)) != is_word(Some(at)) && then(at, fuel),
        Part::Group(ways) => ways.iter().any(|w| run(w, text, at, fuel, then)),
    }
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn finds_what_scripts_look_for() {
        for (p, t, want) in [
            ("[A-Z]+", "abcBTCusd", Some("BTC")),
            (r"\d+(\.\d+)?", "x 12.50 y", Some("12.50")),
            ("^(BTC|ETH)USD", "ETHUSDT", Some("ETHUSD")),
            (r"[\w.]+:", "NASDAQ:AAPL", Some("NASDAQ:")),
            ("a.*?c", "abcabc", Some("abc")),
            (r"\bfoo\b", "a foo b", Some("foo")),
            ("x{2,3}", "axxxxb", Some("xxx")),
            ("z", "abc", None),
            ("(", "abc", None),
            ("[^:]+$", "NYSE:F", Some("F")),
            ("(a*)*b", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", None),
        ] {
            assert_eq!(find(p, t).as_deref(), want, "{p} in {t}");
        }
    }
}
