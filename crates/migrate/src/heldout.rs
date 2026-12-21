//! Extra cases the agent never sees, derived from its own.
//!
//! The agent writes both the cases and the port, so a port could be fitted to
//! exactly those cases. Each derived case changes one value of an existing
//! case and keeps its JSON type, so it stays a plausible input: a number
//! moves by one, flips sign or becomes zero, a string loses a character, or
//! the value is swapped for the one at the same place in another case.

use serde_json::Value;
use std::collections::HashSet;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }
}

enum Step<'a> {
    Index(usize),
    Key(&'a str),
}

fn leaves<'a>(value: &'a Value, path: &mut Vec<Step<'a>>, out: &mut Vec<Vec<Step<'a>>>) {
    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(Step::Index(index));
                leaves(item, path, out);
                path.pop();
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                path.push(Step::Key(key));
                leaves(item, path, out);
                path.pop();
            }
        }
        Value::Null => {}
        _ => out.push(
            path.iter()
                .map(|s| match s {
                    Step::Index(i) => Step::Index(*i),
                    Step::Key(k) => Step::Key(k),
                })
                .collect(),
        ),
    }
}

fn at<'a>(value: &'a Value, path: &[Step]) -> Option<&'a Value> {
    path.iter().try_fold(value, |v, step| match step {
        Step::Index(i) => v.get(i),
        Step::Key(k) => v.get(k),
    })
}

fn at_mut<'a>(value: &'a mut Value, path: &[Step]) -> Option<&'a mut Value> {
    path.iter().try_fold(value, |v, step| match step {
        Step::Index(i) => v.get_mut(i),
        Step::Key(k) => v.get_mut(k),
    })
}

fn same_type(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.is_f64() == y.is_f64(),
        (Value::String(_), Value::String(_)) | (Value::Bool(_), Value::Bool(_)) => true,
        _ => false,
    }
}

fn changed(leaf: &Value, random: &mut Random) -> Option<Value> {
    Some(match leaf {
        Value::Bool(b) => Value::Bool(!b),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64()?;
            let next = match random.below(5) {
                0 => f + 1.0,
                1 => f - 1.0,
                2 => -f,
                3 => f + 0.5,
                _ => 0.0,
            };
            Value::from(next)
        }
        Value::Number(n) => {
            let i = n.as_i64()?;
            let next = match random.below(4) {
                0 => i.checked_add(1)?,
                1 => i.checked_sub(1)?,
                2 => i.checked_neg()?,
                _ => 0,
            };
            Value::from(next)
        }
        Value::String(s) => {
            let mut chars: Vec<char> = s.chars().collect();
            match random.below(3) {
                0 => {
                    chars.pop()?;
                }
                1 => {
                    if chars.is_empty() {
                        return None;
                    }
                    chars.remove(random.below(chars.len()));
                }
                _ => {
                    let c = *chars.first()?;
                    chars.push(c);
                }
            }
            Value::String(chars.into_iter().collect())
        }
        _ => return None,
    })
}

/// Up to `count` cases that are not among `cases`. The same cases and count
/// always give the same result, so a check can be repeated.
pub fn derive(cases: &[Value], count: usize) -> Vec<Value> {
    let mut seen: HashSet<String> = cases.iter().map(Value::to_string).collect();
    let seed = seen.iter().fold(0x9e37_79b9_7f4a_7c15u64, |acc, text| {
        acc ^ text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    });
    let mut random = Random(seed | 1);
    let mut out = Vec::new();
    if cases.is_empty() {
        return out;
    }
    for _ in 0..count.saturating_mul(20) {
        if out.len() == count {
            break;
        }
        let base = &cases[random.below(cases.len())];
        let mut paths = Vec::new();
        leaves(base, &mut Vec::new(), &mut paths);
        if paths.is_empty() {
            continue;
        }
        let path = &paths[random.below(paths.len())];
        let leaf = at(base, path).expect("path came from this value");
        let replacement = if random.below(3) == 0 {
            at(&cases[random.below(cases.len())], path).filter(|other| same_type(leaf, other)).cloned()
        } else {
            changed(leaf, &mut random)
        };
        let Some(replacement) = replacement else { continue };
        let mut case = base.clone();
        *at_mut(&mut case, path).expect("path came from this value") = replacement;
        if seen.insert(case.to_string()) {
            out.push(case);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn derived_cases_are_new_repeatable_and_keep_their_shape() {
        let cases = vec![json!({"w": 10, "h": 2.5, "name": "ab"}), json!({"w": 7, "h": 1.0, "name": "xyz"})];
        let derived = derive(&cases, 30);
        assert!(derived.len() >= 20, "{}", derived.len());
        assert_eq!(derived, derive(&cases, 30));
        for case in &derived {
            assert!(!cases.contains(case));
            assert!(case["w"].is_i64() && case["h"].is_f64() && case["name"].is_string(), "{case}");
        }
    }

    #[test]
    fn nothing_is_derived_from_cases_without_values() {
        assert!(derive(&[json!(null), json!([])], 5).is_empty());
    }
}
