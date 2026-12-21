//! Which lines of a JavaScript or TypeScript unit the cases execute, from
//! the block coverage Node writes when NODE_V8_COVERAGE is set.

use serde_json::{Value, json};
use std::path::Path;

/// Execution count for each UTF-16 unit of a source: V8 lists ranges outer
/// first, so a later, narrower range overrides the one around it.
fn counts(length: usize, functions: &Value) -> Vec<u64> {
    let mut counts = vec![0u64; length];
    for function in functions.as_array().into_iter().flatten() {
        for range in function["ranges"].as_array().into_iter().flatten() {
            let start = range["startOffset"].as_u64().unwrap_or(0) as usize;
            let end = (range["endOffset"].as_u64().unwrap_or(0) as usize).min(length);
            let count = range["count"].as_u64().unwrap_or(0);
            if start < end {
                counts[start..end].fill(count);
            }
        }
    }
    counts
}

/// Lines `start..=end` (1-based) of `source` that are not blank, and those
/// among them where nothing ran.
fn lines(source: &str, counts: &[u64], start: u64, end: u64) -> (u64, Vec<u64>) {
    let (mut total, mut missed, mut offset) = (0, Vec::new(), 0usize);
    for (index, line) in source.split('\n').enumerate() {
        let number = index as u64 + 1;
        let mut position = offset;
        let (mut any, mut ran) = (false, false);
        for character in line.chars() {
            if !character.is_whitespace() {
                any = true;
                ran |= counts.get(position).is_some_and(|count| *count > 0);
            }
            position += character.len_utf16();
        }
        offset = position + 1;
        if any && number >= start && number <= end {
            total += 1;
            if !ran {
                missed.push(number);
            }
        }
    }
    (total, missed)
}

/// The same report as the Python coverage script, from the files Node left
/// in `dir`. None when a unit's file was never loaded.
pub fn report(dir: &Path, repo: &Path, units: &Value) -> Option<Value> {
    let mut scripts: Vec<Value> = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let text = std::fs::read_to_string(entry.path()).ok()?;
        let file: Value = serde_json::from_str(&text).ok()?;
        scripts.extend(file["result"].as_array().into_iter().flatten().cloned());
    }
    let mut out = Vec::new();
    for unit in units.as_array()? {
        let path = repo.join(unit["file"].as_str()?);
        let path = path.canonicalize().unwrap_or(path);
        let url = format!("file://{}", path.display());
        let script = scripts.iter().find(|script| script["url"].as_str() == Some(&url))?;
        let source = std::fs::read_to_string(&path).ok()?;
        let counts = counts(source.encode_utf16().count(), &script["functions"]);
        let (total, missed) = lines(&source, &counts, unit["startLine"].as_u64()?, unit["endLine"].as_u64()?);
        out.push(json!({"id": unit["id"], "lines": total, "executed": total - missed.len() as u64, "missed": missed}));
    }
    Some(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_that_never_ran_is_reported_by_line() {
        let source = "function f(x) {\n  if (x) {\n    return 1;\n  }\n\n  return 2;\n}\n";
        let branch = source.find("{\n    return 1").unwrap();
        let functions = json!([
            {"ranges": [{"startOffset": 0, "endOffset": source.len(), "count": 1}]},
            {"ranges": [
                {"startOffset": 0, "endOffset": source.len() - 1, "count": 5},
                {"startOffset": branch, "endOffset": source.find("}\n\n").unwrap() + 1, "count": 0},
            ]},
        ]);
        let counts = counts(source.len(), &functions);
        assert_eq!(lines(source, &counts, 1, 7), (6, vec![3, 4]));
    }
}
