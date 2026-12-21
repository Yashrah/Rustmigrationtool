//! The gate. Both sides are run on the same cases by this tool, never by the
//! agent, and their outputs are compared line by line.
//!
//! A runner is any command invoked as
//!
//!   <command> <cases.jsonl> <out.jsonl> <repeat>
//!
//! It reads one JSON value per line from cases.jsonl, calls the code under
//! test on each, runs that whole loop `repeat` times, writes one line per
//! case to out.jsonl (`{"ok": <result>}` or `{"err": "<ErrorType>"}`) and
//! prints one JSON object on stdout: `{"loop_ns": [<ns for each repeat>]}`.
//! Only the loop is timed, so start-up and file I/O are excluded.

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

pub struct Side {
    pub outputs: Vec<Value>,
    pub loop_ns: Vec<f64>,
}

impl Side {
    pub fn median_ns(&self) -> f64 {
        let mut sorted = self.loop_ns.clone();
        sorted.sort_by(f64::total_cmp);
        match sorted.len() {
            0 => f64::NAN,
            n if n % 2 == 1 => sorted[n / 2],
            n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
        }
    }
}

pub fn run_side(command: &[String], cwd: &Path, cases: &Path, out: &Path, repeat: u32) -> Result<Side, String> {
    let _ = std::fs::remove_file(out);
    let label = command.join(" ");
    let output = Command::new(&command[0])
        .args(&command[1..])
        .arg(cases)
        .arg(out)
        .arg(repeat.to_string())
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("could not start `{label}`: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(25).collect();
        return Err(format!(
            "`{label}` exited with {}:\n{}",
            output.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let timing: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Value>(line).ok().filter(|v| v["loop_ns"].is_array()))
        .ok_or_else(|| format!("`{label}` did not print {{\"loop_ns\": [...]}} on stdout"))?;
    let loop_ns = timing["loop_ns"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
    let text = std::fs::read_to_string(out).map_err(|e| format!("`{label}` wrote no {}: {e}", out.display()))?;
    let outputs = text
        .lines()
        .enumerate()
        .map(|(i, line)| serde_json::from_str(line).map_err(|e| format!("{} line {}: {e}", out.display(), i + 1)))
        .collect::<Result<_, _>>()?;
    Ok(Side { outputs, loop_ns })
}

/// How numbers are compared. Python tells 1 from 1.0, JavaScript cannot.
#[derive(Clone, Copy)]
pub struct Numbers {
    pub int_equals_float: bool,
    /// Largest accepted difference between two floats; 0 means identical.
    pub tolerance: f64,
}

pub fn same(a: &Value, b: &Value, numbers: Numbers) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if !x.is_f64() && !y.is_f64() {
                return x == y;
            }
            if x.is_f64() != y.is_f64() && !numbers.int_equals_float {
                return false;
            }
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            x == y || (x - y).abs() <= numbers.tolerance
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y, numbers)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w, numbers)))
        }
        _ => a == b,
    }
}

pub struct Outcome {
    pub cases: usize,
    pub matching: usize,
    pub errors_expected: usize,
    /// Up to ten mismatches: case number, input, expected, actual.
    pub mismatches: Vec<Value>,
    pub reference_ns: f64,
    pub port_ns: f64,
    pub repeat: u32,
    /// Cases the agent did not see: how many were run and how many matched.
    pub held_out: Option<(usize, usize)>,
    /// Per original unit: lines holding code, how many the cases executed, and which they missed.
    pub coverage: Option<Value>,
}

impl Outcome {
    pub fn passed(&self) -> bool {
        self.cases > 0 && self.matching == self.cases
    }

    pub fn speedup(&self) -> f64 {
        self.reference_ns / self.port_ns
    }

    pub fn to_json(&self) -> Value {
        json!({
            "cases": self.cases,
            "matching": self.matching,
            "casesRaisingInReference": self.errors_expected,
            "mismatches": self.mismatches,
            "repeat": self.repeat,
            "referenceMedianMs": self.reference_ns / 1e6,
            "portMedianMs": self.port_ns / 1e6,
            "referenceNsPerCase": self.reference_ns / self.cases.max(1) as f64,
            "portNsPerCase": self.port_ns / self.cases.max(1) as f64,
            "speedup": self.speedup(),
            "coverage": self.coverage,
            "heldOut": self.held_out.map(|(cases, matching)| json!({"cases": cases, "matching": matching})),
        })
    }
}

pub struct Gate<'a> {
    pub reference: &'a [String],
    pub reference_cwd: &'a Path,
    pub port: &'a [String],
    pub port_cwd: &'a Path,
    pub cases: &'a Path,
    pub scratch: &'a Path,
    pub repeat: u32,
    pub numbers: Numbers,
}

/// A pass over the cases shorter than this is repeated more times.
const MIN_PASS_NS: f64 = 20e6;
const MAX_REPEAT: u32 = 1000;

/// Runs one side, and again with more repeats when a pass is too short to
/// time reliably.
fn timed(command: &[String], cwd: &Path, gate: &Gate, out: &str, name: &str, cases: usize) -> Result<Side, String> {
    let out = gate.scratch.join(out);
    let check = |side: Side, repeat: u32| {
        if side.outputs.len() != cases {
            Err(format!("the {name} runner wrote {} lines for {cases} cases", side.outputs.len()))
        } else if side.loop_ns.len() != repeat as usize {
            Err(format!("the {name} runner reported {} timings for {repeat} repeats", side.loop_ns.len()))
        } else {
            Ok(side)
        }
    };
    let side = check(run_side(command, cwd, gate.cases, &out, gate.repeat)?, gate.repeat)?;
    let median = side.median_ns();
    if median >= MIN_PASS_NS || median <= 0.0 {
        return Ok(side);
    }
    let repeat = ((gate.repeat as f64 * MIN_PASS_NS / median).ceil() as u32).clamp(gate.repeat, MAX_REPEAT);
    check(run_side(command, cwd, gate.cases, &out, repeat)?, repeat)
}

pub fn compare(gate: &Gate) -> Result<Outcome, String> {
    let inputs: Vec<String> = std::fs::read_to_string(gate.cases)
        .map_err(|e| format!("no cases file {}: {e}", gate.cases.display()))?
        .lines()
        .map(str::to_string)
        .collect();
    if inputs.is_empty() {
        return Err(format!("{} has no cases", gate.cases.display()));
    }
    let reference = timed(gate.reference, gate.reference_cwd, gate, "expected.jsonl", "reference", inputs.len())?;
    let port = timed(gate.port, gate.port_cwd, gate, "actual.jsonl", "port", inputs.len())?;
    let mut outcome = Outcome {
        cases: inputs.len(),
        matching: 0,
        errors_expected: reference.outputs.iter().filter(|o| o.get("err").is_some()).count(),
        mismatches: Vec::new(),
        reference_ns: reference.median_ns(),
        port_ns: port.median_ns(),
        repeat: reference.loop_ns.len().min(port.loop_ns.len()) as u32,
        held_out: None,
        coverage: None,
    };
    for (index, (expected, actual)) in reference.outputs.iter().zip(&port.outputs).enumerate() {
        if same(expected, actual, gate.numbers) {
            outcome.matching += 1;
        } else if outcome.mismatches.len() < 10 {
            outcome.mismatches.push(json!({
                "case": index + 1,
                "input": serde_json::from_str::<Value>(&inputs[index]).unwrap_or(Value::Null),
                "expected": expected,
                "actual": actual,
            }));
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_compare_by_value() {
        let python = Numbers { int_equals_float: false, tolerance: 0.0 };
        let js = Numbers { int_equals_float: true, tolerance: 0.0 };
        assert!(same(&json!({"ok": 1}), &json!({"ok": 1.0}), js));
        assert!(!same(&json!({"ok": 1}), &json!({"ok": 1.0}), python));
        assert!(!same(&json!({"ok": 1}), &json!({"ok": 1.5}), js));
        assert!(!same(&json!(9007199254740993u64), &json!(9007199254740992u64), js));
        assert!(same(&json!([0.1, "a"]), &json!([0.1000001, "a"]), Numbers { tolerance: 1e-3, ..python }));
        assert!(!same(&json!([0.1]), &json!([0.1000001]), python));
        assert!(!same(&json!({"ok": 1}), &json!({"err": "ValueError"}), js));
        assert!(!same(&json!({"ok": [1]}), &json!({"ok": [1, 2]}), js));
    }
}
