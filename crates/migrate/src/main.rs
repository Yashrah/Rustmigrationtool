//! migrate: port one unit of a repository to Rust, prove it behaves the same
//! and measure the speedup, on your own machine.
//!
//!   migrate candidates <repo> [--top N] [--json]
//!   migrate port <repo> [--unit NAME] [--agent fireworks|claude|codex|droid|custom]
//!                [--model M[,M2...]] [--work DIR] [--attempts N] [--timeout MINUTES]
//!                [--repeat N] [--min-cases N] [--held-out N] [--target-speedup X] [--tolerance T]
//!   migrate batch <repo> [--top N] [--jobs J] [--out DIR] [any option of port]
//!   migrate bind <work dir> [--name MODULE]
//!   migrate verify <work dir> [--repeat N]
//!   migrate doctor
//!
//! `candidates` lists what is worth porting. `port` has a coding agent write
//! the port, then checks it itself: it builds the Rust, runs the original and
//! the port on the same cases, compares every output and times both. A
//! failed check goes back to the agent with the differing cases. `verify`
//! repeats the check on a finished work folder.

mod agent;
mod candidates;
mod coverage;
mod fireworks;
mod heldout;
mod parity;
mod report;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use migrate_discovery::{Language, analyze, report as discovery_report};
use serde_json::{Value, json};
use std::fs::File;

const HARNESS_PY: &str = include_str!("../templates/harness.py");
const HARNESS_MJS: &str = include_str!("../templates/harness.mjs");
const RUNNER_RS: &str = include_str!("../templates/runner.rs");
const CARGO_TOML: &str = include_str!("../templates/Cargo.toml");
const LIB_RS: &str = include_str!("../templates/lib.rs");
const COVERAGE_PY: &str = include_str!("../templates/coverage.py");
const BIND_CARGO: &str = include_str!("../templates/bind/Cargo.toml");
const BIND_BUILD: &str = include_str!("../templates/bind/build.rs");
const BIND_LIB: &str = include_str!("../templates/bind/lib.rs");
const BIND_INIT: &str = include_str!("../templates/bind/__init__.py");
const NODE_CARGO: &str = include_str!("../templates/bind-node/Cargo.toml");
const NODE_BUILD: &str = include_str!("../templates/bind-node/build.rs");
const NODE_LIB: &str = include_str!("../templates/bind-node/lib.rs");
const NODE_INDEX: &str = include_str!("../templates/bind-node/index.mjs");
const TASK_MD: &str = include_str!("../templates/task.md");

struct Args {
    positional: Vec<String>,
    options: Vec<(String, String)>,
    flags: Vec<String>,
}

impl Args {
    fn parse(raw: impl Iterator<Item = String>, flags: &[&str]) -> Result<Self, String> {
        let mut args = Args { positional: Vec::new(), options: Vec::new(), flags: Vec::new() };
        let mut raw = raw;
        while let Some(arg) = raw.next() {
            if flags.contains(&arg.as_str()) {
                args.flags.push(arg);
            } else if let Some(name) = arg.strip_prefix("--") {
                let value = raw.next().ok_or(format!("--{name} needs a value"))?;
                args.options.push((name.to_string(), value));
            } else {
                args.positional.push(arg);
            }
        }
        Ok(args)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, String> {
        match self.get(name) {
            None => Ok(default),
            Some(text) => text.parse().map_err(|_| format!("--{name}: \"{text}\" is not a valid number")),
        }
    }
}

fn discover(repo: &Path, language: Option<&str>) -> Result<(Value, Value), String> {
    let language = match language {
        None => Language::detect(repo),
        Some(name) => Language::parse(name).ok_or(format!("unsupported language: {name}"))?,
    };
    let meta = discovery_report::Meta { repo_url: None, commit: None, generated_at: String::new() };
    Ok(discovery_report::assemble(analyze(repo, language), &meta))
}

fn repo_dir(args: &Args) -> Result<PathBuf, String> {
    let path = args.positional.first().ok_or("missing <repo>")?;
    match PathBuf::from(path).canonicalize() {
        Ok(dir) if dir.is_dir() => Ok(dir),
        _ => Err(format!("not a directory: {path}")),
    }
}

fn cmd_candidates(args: &Args) -> Result<bool, String> {
    let repo = repo_dir(args)?;
    let (discovery, details) = discover(&repo, args.get("language"))?;
    let ranked = candidates::rank(&discovery, &details);
    if args.flags.iter().any(|f| f == "--json") {
        println!("{}", serde_json::to_string_pretty(&candidates::to_json(&ranked)).unwrap());
        return Ok(true);
    }
    let top = args.number("top", 20usize)?;
    println!(
        "{} units in {}; {} have no side effects anywhere in their dependencies.\n",
        details["units"].as_array().map_or(0, Vec::len),
        repo.display(),
        ranked.len()
    );
    print!("{}", candidates::table(&ranked, top));
    if let Some(best) = ranked.first() {
        println!("\nPort one with:  migrate port {} --unit '{}'", repo.display(), best.id);
    }
    Ok(true)
}

struct Job {
    repo: PathBuf,
    work: PathBuf,
    language: String,
    unit: String,
    repeat: u32,
    min_cases: usize,
    held_out: usize,
    tolerance: f64,
    /// The unit and its dependencies: id, file, startLine, endLine.
    units: Value,
}

impl Job {
    fn ext(&self) -> &'static str {
        if self.language == "python" { "py" } else { "mjs" }
    }

    fn reference(&self) -> Vec<String> {
        let program = if self.language == "python" {
            std::env::var("MIGRATE_PYTHON").unwrap_or("python3".to_string())
        } else {
            std::env::var("MIGRATE_NODE").unwrap_or("node".to_string())
        };
        vec![program, format!("reference/harness.{}", self.ext())]
    }

    /// (Re)writes the files the agent must not own: both timing harnesses.
    fn write_harnesses(&self) -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        std::fs::create_dir_all(self.work.join("reference")).map_err(io)?;
        std::fs::create_dir_all(self.work.join("rust/src/bin")).map_err(io)?;
        let harness = if self.language == "python" {
            HARNESS_PY.replace("__REPO__", &self.repo.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
        } else {
            HARNESS_MJS.to_string()
        };
        std::fs::write(self.work.join(format!("reference/harness.{}", self.ext())), harness).map_err(io)?;
        std::fs::write(self.work.join("rust/src/bin/runner.rs"), RUNNER_RS).map_err(io)?;
        for (path, content) in [("rust/Cargo.toml", CARGO_TOML), ("rust/src/lib.rs", LIB_RS)] {
            if !self.work.join(path).exists() {
                std::fs::write(self.work.join(path), content).map_err(io)?;
            }
        }
        // Work folders made before floats were parsed exactly still name plain serde_json.
        let manifest = self.work.join("rust/Cargo.toml");
        let text = std::fs::read_to_string(&manifest).map_err(io)?;
        if text.lines().any(|line| line == "serde_json = \"1\"") {
            let exact = "serde_json = { version = \"1\", features = [\"float_roundtrip\"] }";
            std::fs::write(&manifest, text.replace("serde_json = \"1\"\n", &format!("{exact}\n"))).map_err(io)?;
        }
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let job = json!({
            "repo": self.repo, "language": self.language, "unit": self.unit,
            "repeat": self.repeat, "minCases": self.min_cases, "heldOut": self.held_out, "tolerance": self.tolerance,
            "units": self.units,
        });
        std::fs::write(self.work.join("job.json"), serde_json::to_string_pretty(&job).unwrap())
            .map_err(|e| e.to_string())
    }

    fn load(work: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(work.join("job.json"))
            .map_err(|_| format!("{} is not a migrate work folder (no job.json)", work.display()))?;
        let job: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Ok(Job {
            repo: PathBuf::from(job["repo"].as_str().unwrap_or("")),
            work: work.to_path_buf(),
            language: job["language"].as_str().unwrap_or("python").to_string(),
            unit: job["unit"].as_str().unwrap_or("").to_string(),
            repeat: job["repeat"].as_u64().unwrap_or(5) as u32,
            min_cases: job["minCases"].as_u64().unwrap_or(50) as usize,
            held_out: job["heldOut"].as_u64().unwrap_or(0) as usize,
            tolerance: job["tolerance"].as_f64().unwrap_or(0.0),
            units: job["units"].clone(),
        })
    }

    fn cargo(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new(std::env::var("CARGO").unwrap_or("cargo".to_string()))
            .args(args)
            .current_dir(self.work.join("rust"))
            .output()
            .map_err(|e| format!("could not run cargo: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = text.lines().collect();
        Err(format!("`cargo {}` failed:\n{}", args.join(" "), lines[lines.len().saturating_sub(60)..].join("\n")))
    }

    /// Everything the tool checks itself. Err is feedback for the agent.
    fn gate(&self) -> Result<parity::Outcome, String> {
        self.write_harnesses()?;
        let cases = self.work.join("cases.jsonl");
        let count = std::fs::read_to_string(&cases)
            .map_err(|_| "cases.jsonl is missing from the work folder".to_string())?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count();
        if count < self.min_cases {
            return Err(format!("cases.jsonl has {count} cases; at least {} are required", self.min_cases));
        }
        if !self.work.join(format!("reference/adapter.{}", self.ext())).exists() {
            return Err(format!("reference/adapter.{} is missing", self.ext()));
        }
        self.cargo(&["build", "--release"])?;
        self.cargo(&["test", "--release"])?;
        let numbers = parity::Numbers { int_equals_float: self.language != "python", tolerance: self.tolerance };
        let port = ["rust/target/release/runner".to_string()];
        let mut outcome = parity::compare(&parity::Gate {
            reference: &self.reference(),
            reference_cwd: &self.work,
            port: &port,
            port_cwd: &self.work,
            cases: &cases,
            scratch: &self.work,
            repeat: self.repeat,
            numbers,
        })?;
        if outcome.errors_expected == outcome.cases {
            return Err(
                "the original raised on every case, so nothing is being compared; fix the adapter or the cases"
                    .to_string(),
            );
        }
        if !outcome.passed() {
            return Err(format!(
                "{} of {} cases match the original. First differences:\n{}",
                outcome.matching,
                outcome.cases,
                differences(&outcome)
            ));
        }
        if self.held_out > 0 {
            let extra = self.held_out_gate(&cases, &port, numbers)?;
            if !extra.passed() {
                return Err(format!(
                    "All {} cases in cases.jsonl match, but the tool also runs inputs you have not seen, made by changing one value of one of your cases (same JSON type). {} of {} of those match the original. The port must behave like the original on every input, not only the listed ones. First differences:\n{}",
                    outcome.cases,
                    extra.matching,
                    extra.cases,
                    differences(&extra)
                ));
            }
            outcome.held_out = Some((extra.cases, extra.matching));
        }
        outcome.coverage = self.coverage(&cases);
        Ok(outcome)
    }

    /// Which lines of the original units the cases execute. None when it cannot be measured, which never fails a port.
    fn coverage(&self, cases: &Path) -> Option<Value> {
        if !self.units.is_array() {
            return None;
        }
        if self.language != "python" {
            let scratch = std::env::temp_dir().join(format!("migrate-coverage-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&scratch);
            std::fs::create_dir_all(&scratch).ok()?;
            let command = self.reference();
            let ran = Command::new(&command[0])
                .args(&command[1..])
                .arg(cases)
                .arg(scratch.join("out.jsonl"))
                .arg("1")
                .env("NODE_V8_COVERAGE", scratch.join("v8"))
                .current_dir(&self.work)
                .output();
            let report = ran
                .ok()
                .filter(|o| o.status.success())
                .and_then(|_| coverage::report(&scratch.join("v8"), &self.repo, &self.units));
            let _ = std::fs::remove_dir_all(&scratch);
            return report;
        }
        let repo = self.repo.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let script = self.work.join("reference/coverage.py");
        std::fs::write(&script, COVERAGE_PY.replace("__REPO__", &repo)).ok()?;
        let units = std::env::temp_dir().join(format!("migrate-units-{}.json", std::process::id()));
        std::fs::write(&units, self.units.to_string()).ok()?;
        let output =
            Command::new(&self.reference()[0]).arg(&script).arg(cases).arg(&units).current_dir(&self.work).output();
        let _ = std::fs::remove_file(&units);
        let stdout = String::from_utf8_lossy(&output.ok()?.stdout).into_owned();
        let report = stdout.lines().rev().find_map(|line| serde_json::from_str::<Value>(line).ok())?;
        report["coverage"].is_array().then(|| report["coverage"].clone())
    }

    /// Runs both sides on cases derived from the agent's, in a folder outside
    /// the work folder so they are never left where the agent can read them.
    fn held_out_gate(
        &self,
        cases: &Path,
        port: &[String],
        numbers: parity::Numbers,
    ) -> Result<parity::Outcome, String> {
        let listed: Vec<Value> = std::fs::read_to_string(cases)
            .map_err(|e| e.to_string())?
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let derived = heldout::derive(&listed, self.held_out);
        let scratch = std::env::temp_dir().join(format!("migrate-held-out-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
        let file = scratch.join("cases.jsonl");
        let text: String = derived.iter().map(|c| format!("{c}\n")).collect();
        std::fs::write(&file, text).map_err(|e| e.to_string())?;
        let outcome = if derived.is_empty() {
            Err("no extra cases could be derived from cases.jsonl".to_string())
        } else {
            parity::compare(&parity::Gate {
                reference: &self.reference(),
                reference_cwd: &self.work,
                port,
                port_cwd: &self.work,
                cases: &file,
                scratch: &scratch,
                repeat: 1,
                numbers,
            })
        };
        let _ = std::fs::remove_dir_all(&scratch);
        outcome
    }
}

fn differences(outcome: &parity::Outcome) -> String {
    outcome
        .mismatches
        .iter()
        .map(|m| format!("  case {}: input {}  expected {}  got {}", m["case"], m["input"], m["expected"], m["actual"]))
        .collect::<Vec<_>>()
        .join("\n")
}

fn slug(unit: &str) -> String {
    let name: String =
        unit.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    name.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

fn prompt(job: &Job, units: &candidates::Units, closure: &[String], target: Option<f64>, feedback: &str) -> String {
    let unit = units.get(&job.unit).unwrap();
    let listing: Vec<String> = closure
        .iter()
        .filter_map(|id| {
            let u = units.get(id)?;
            Some(format!(
                "- `{id}` ({} lines {}-{}){}",
                u["file"].as_str().unwrap_or(""),
                u["startLine"],
                u["endLine"],
                u["doc"].as_str().filter(|d| !d.is_empty()).map(|d| format!(": {d}")).unwrap_or_default()
            ))
        })
        .collect();
    let mut hazards: Vec<String> = Vec::new();
    for id in closure {
        for hazard in units.get(id).and_then(|u| u["hazards"].as_array()).into_iter().flatten() {
            let line = format!(
                "- `{}` line {}: {} ({})",
                id.rsplit("::").next().unwrap_or(id),
                hazard["line"],
                hazard["note"].as_str().or(hazard["detail"].as_str()).unwrap_or(""),
                hazard["kind"].as_str().unwrap_or("")
            );
            if !hazards.contains(&line) {
                hazards.push(line);
            }
        }
    }
    let hazards = if hazards.is_empty() {
        String::new()
    } else {
        format!("## Places where Rust behaves differently by default\n\n{}", hazards.join("\n"))
    };
    let adapter = if job.language == "python" {
        "defines `call(case)`, which calls the original code on one case and returns its result. The repository root is already on `sys.path`."
    } else {
        "exports `call(item)`, which calls the original code on one case and returns its result. Import the original by absolute path; if it is TypeScript, compile it into the work folder first and import the output."
    };
    TASK_MD
        .replace("__UNIT__", &job.unit)
        .replace("__LANGUAGE__", if job.language == "python" { "Python" } else { "JavaScript/TypeScript" })
        .replace("__REPO__", &job.repo.to_string_lossy())
        .replace("__FILE__", unit["file"].as_str().unwrap_or(""))
        .replace("__START__", &unit["startLine"].to_string())
        .replace("__END__", &unit["endLine"].to_string())
        .replace("__WORK__", &job.work.to_string_lossy())
        .replace("__CLOSURE__", &listing.join("\n"))
        .replace("__HAZARDS__", &hazards)
        .replace("__MIN_CASES__", &job.min_cases.to_string())
        .replace("__EXT__", job.ext())
        .replace("__ADAPTER__", adapter)
        .replace("__REFERENCE__", &job.reference().join(" "))
        .replace(
            "__TARGET__",
            &target.map(|t| format!("The target is at least {t}x faster than the original.")).unwrap_or_default(),
        )
        .replace(
            "__NUMBERS__",
            if job.language == "python" {
                "An integer and a float are different: where the original returns `1.0`, return a float, not `1`."
            } else {
                "A number is a number: `1` and `1.0` are the same."
            },
        )
        .replace("__FEEDBACK__", feedback)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == "target" {
            continue;
        }
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn cmd_port(args: &Args) -> Result<bool, String> {
    let repo = repo_dir(args)?;
    let (discovery, details) = discover(&repo, args.get("language"))?;
    let best = candidates::rank(&discovery, &details).into_iter().next();
    let name = match (args.get("unit"), &best) {
        (Some(name), _) => name,
        (None, Some(best)) => {
            println!("No --unit given: taking the top candidate (see `migrate candidates`).");
            best.id.as_str()
        }
        (None, None) => return Err("no unit without side effects was found; name one with --unit".to_string()),
    };
    let units = candidates::Units::new(&details);
    let unit = match units.find(name).as_slice() {
        [] => return Err(format!("no unit named \"{name}\" in {}", repo.display())),
        [one] => one.to_string(),
        many => {
            return Err(format!("\"{name}\" matches {} units; use the full id:\n  {}", many.len(), many.join("\n  ")));
        }
    };
    let closure = units.closure(&unit);
    let work = match args.get("work") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(".migrate").join(slug(&unit)),
    };
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let work = work.canonicalize().map_err(|e| e.to_string())?;
    let job = Job {
        repo: repo.clone(),
        work: work.clone(),
        language: discovery["summary"]["language"].as_str().unwrap_or("python").to_string(),
        unit: unit.clone(),
        repeat: args.number("repeat", 5u32)?.max(1),
        min_cases: args.number("min-cases", 50usize)?,
        held_out: args.number("held-out", 200usize)?,
        tolerance: args.number("tolerance", 0.0f64)?,
        units: closure
            .iter()
            .filter_map(|id| units.get(id))
            .map(|u| json!({"id": u["id"], "file": u["file"], "startLine": u["startLine"], "endLine": u["endLine"]}))
            .collect(),
    };
    job.save()?;
    job.write_harnesses()?;
    let target: Option<f64> = args.get("target-speedup").map(|_| args.number("target-speedup", 0.0)).transpose()?;
    let attempts = args.number("attempts", 3u32)?.max(1);
    // --model a,b: the first attempt uses a, later attempts move down the list.
    let models: Vec<String> = args
        .get("model")
        .map(str::to_string)
        .or(std::env::var("AGENT_MODEL").ok())
        .map(|list| list.split(',').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    let mut agent = agent::Agent {
        name: match args.get("agent").map(str::to_string).or(std::env::var("AGENT").ok()) {
            Some(name) => name,
            None => available_agent().ok_or(
                "no coding agent found. Set FIREWORKS_API_KEY, install claude, codex or droid, or set AGENT_COMMAND; `migrate doctor` shows what is present",
            )?,
        },
        model: models.first().cloned(),
        timeout: Duration::from_secs(args.number("timeout", 30u64)? * 60),
        read_roots: vec![repo.clone()],
    };

    let effects: Vec<&str> = closure
        .iter()
        .filter_map(|id| units.get(id))
        .flat_map(|u| u["effects"].as_array().into_iter().flatten().filter_map(Value::as_str))
        .collect();
    println!("Porting {unit}");
    println!("  with {} inside the repository", plural(closure.len() - 1, "dependency"));
    if !effects.is_empty() {
        let mut kinds = effects.clone();
        kinds.sort_unstable();
        kinds.dedup();
        println!("  warning: this code has side effects ({}); only its return values are compared", kinds.join(", "));
    }
    println!("  work folder {}", work.display());
    println!(
        "  agent {}{}\n",
        agent.name,
        if models.is_empty() { String::new() } else { format!(" ({})", models.join(", then ")) }
    );

    let mut events: Vec<Value> = Vec::new();
    let mut feedback = String::new();
    let mut accepted: Option<parity::Outcome> = None;
    for attempt in 1..=attempts {
        let label = if accepted.is_some() { "optimize" } else { "port" };
        let text = prompt(&job, &units, &closure, target, &feedback);
        std::fs::write(work.join("task.md"), &text).map_err(|e| e.to_string())?;
        if let Some(model) = models.get(attempt as usize - 1).or(models.last()) {
            agent.model = Some(model.clone());
        }
        let with = if models.len() > 1 {
            format!(" with {}", agent.model.as_deref().unwrap_or_default())
        } else {
            String::new()
        };
        println!("[{attempt}/{attempts}] {label}: agent working{with}...");
        let log = work.join(format!("agent-{attempt}.log"));
        let finished = with_progress(&work, || agent.run(&text, &work, &log))?;
        println!(
            "[{attempt}/{attempts}] agent {} after {}",
            if finished.timed_out {
                "timed out"
            } else if finished.success {
                "done"
            } else {
                "exited with an error"
            },
            duration(finished.seconds)
        );
        print!("[{attempt}/{attempts}] checking: build, tests, parity, timing... ");
        flush();
        let checked = job.gate();
        let mut event = json!({"attempt": attempt, "step": label, "model": agent.model, "agentSeconds": finished.seconds, "timedOut": finished.timed_out, "tokens": finished.tokens.map(|(i, o)| json!({"prompt": i, "completion": o}))});
        match checked {
            Ok(outcome) => {
                println!("{} of {} match, {:.1}x faster", outcome.matching, outcome.cases, outcome.speedup());
                event["result"] = outcome.to_json();
                events.push(event);
                let better = accepted.as_ref().is_none_or(|kept| outcome.speedup() > kept.speedup());
                if better {
                    let _ = std::fs::remove_dir_all(work.join("accepted"));
                    copy_dir(&work.join("rust"), &work.join("accepted")).map_err(|e| e.to_string())?;
                    accepted = Some(outcome);
                }
                let kept = accepted.as_ref().unwrap();
                match target {
                    Some(target) if kept.speedup() < target && attempt < attempts => {
                        feedback = format!(
                            "## Optimize\n\nThe port in `rust/` is correct: all {} cases match. It is {:.1}x faster than the original ({:.0} ns per case against {:.0} ns); the target is {target}x. Make `call` faster without changing any result. Profile before changing code, and keep every case matching: a version that fails a case is thrown away.",
                            kept.cases,
                            kept.speedup(),
                            kept.port_ns / kept.cases as f64,
                            kept.reference_ns / kept.cases as f64
                        );
                    }
                    _ => break,
                }
            }
            Err(problem) => {
                println!("failed");
                println!("{}", indent(&first_lines(&problem, 12)));
                event["problem"] = json!(problem);
                events.push(event);
                if accepted.is_some() {
                    // An optimization broke something: go back to the accepted version.
                    let _ = std::fs::remove_dir_all(work.join("rust/src"));
                    copy_dir(&work.join("accepted"), &work.join("rust")).map_err(|e| e.to_string())?;
                    feedback = format!(
                        "## Optimize\n\nYour last change was thrown away because the check failed, and `rust/` is back to the accepted version. Try a different optimization.\n\n```\n{problem}\n```"
                    );
                } else {
                    feedback = format!(
                        "## The previous attempt was rejected\n\nYour earlier files are still in the work folder. Fix this and check again:\n\n```\n{problem}\n```"
                    );
                }
            }
        }
    }

    let passed = accepted.is_some();
    let result = json!({
        "unit": unit,
        "repo": repo,
        "language": job.language,
        "closure": closure,
        "agent": agent.name,
        "model": if models.is_empty() { Value::Null } else { json!(models.join(", then ")) },
        "passed": passed,
        "targetSpeedup": target,
        "result": accepted.as_ref().map(parity::Outcome::to_json),
        "attempts": events,
    });
    std::fs::write(work.join("result.json"), serde_json::to_string_pretty(&result).unwrap())
        .map_err(|e| e.to_string())?;
    std::fs::write(work.join("report.html"), report::html(&result, &units)).map_err(|e| e.to_string())?;
    std::fs::write(work.join("PORT_REPORT.md"), report::markdown(&result)).map_err(|e| e.to_string())?;
    println!();
    match &accepted {
        Some(outcome) => {
            print!("{}", summary(outcome));
            if let Some(target) = target.filter(|t| outcome.speedup() < *t) {
                println!("  The {target}x target was not reached.");
            }
            println!("\n  Rust crate  {}", work.join("rust").display());
        }
        None => println!("No port was accepted after {}.", plural(attempts as usize, "attempt")),
    }
    println!("  Report      {}", work.join("report.html").display());
    Ok(passed)
}

/// Ports the top candidates one after another (or `--jobs` at a time), each
/// as its own `migrate port`, and writes one page listing the results.
fn cmd_batch(args: &Args) -> Result<bool, String> {
    let repo = repo_dir(args)?;
    let (discovery, details) = discover(&repo, args.get("language"))?;
    let top = args.number("top", 5usize)?;
    let jobs = args.number("jobs", 1usize)?.max(1);
    let out = PathBuf::from(args.get("out").unwrap_or(".migrate"));
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let out = out.canonicalize().map_err(|e| e.to_string())?;
    // A unit already ported as a dependency of an earlier pick is skipped.
    let mut covered: Vec<String> = Vec::new();
    let mut picks: Vec<String> = Vec::new();
    for candidate in candidates::rank(&discovery, &details) {
        if picks.len() == top {
            break;
        }
        if !covered.contains(&candidate.id) {
            covered.extend(candidate.closure.iter().cloned());
            picks.push(candidate.id);
        }
    }
    if picks.is_empty() {
        return Err("no unit without side effects was found".to_string());
    }
    println!("Porting {} from {}, {jobs} at a time\n", plural(picks.len(), "unit"), repo.display());
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(picks.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(unit) = picks.get(index) else { break };
                    let work = out.join(slug(unit));
                    let mut command = Command::new(&exe);
                    command.arg("port").arg(&repo).args(["--unit", unit, "--work"]).arg(&work);
                    for (name, value) in &args.options {
                        if !["top", "jobs", "out", "unit", "work"].contains(&name.as_str()) {
                            command.arg(format!("--{name}")).arg(value);
                        }
                    }
                    if jobs > 1 {
                        let log = File::create(out.join(format!("{}.log", slug(unit))));
                        if let Ok(log) = log {
                            if let Ok(copy) = log.try_clone() {
                                command.stderr(copy);
                            }
                            command.stdout(log);
                        }
                    }
                    let passed = command.status().is_ok_and(|status| status.success());
                    if jobs > 1 {
                        println!("  {}  {unit}", if passed { "passed" } else { "failed" });
                    }
                }
            });
        }
    });
    let results: Vec<Value> = picks
        .iter()
        .map(|unit| {
            let folder = slug(unit);
            std::fs::read_to_string(out.join(&folder).join("result.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .map(|mut result| {
                    result["folder"] = json!(folder);
                    result
                })
                .unwrap_or_else(|| json!({"unit": unit, "folder": folder, "passed": false, "attempts": []}))
        })
        .collect();
    let passed = results.iter().filter(|r| r["passed"].as_bool().unwrap_or(false)).count();
    std::fs::write(out.join("summary.json"), serde_json::to_string_pretty(&results).unwrap())
        .map_err(|e| e.to_string())?;
    std::fs::write(out.join("index.html"), report::index(&repo.display().to_string(), &results))
        .map_err(|e| e.to_string())?;
    println!("\n{passed} of {} ported and checked", plural(results.len(), "unit"));
    for result in &results {
        let line = match result["result"]["speedup"].as_f64() {
            Some(speedup) => format!("{speedup:>7.1}x  {} cases match", result["result"]["cases"]),
            None => "  failed".to_string(),
        };
        println!("  {line}  {}", result["unit"].as_str().unwrap_or(""));
    }
    println!("  Summary     {}", out.join("index.html").display());
    Ok(passed == results.len())
}

/// Builds an extension module around a finished port for the original's own
/// language (Python through PyO3, Node through napi-rs), then repeats the
/// parity check and the timing through it, called from that language.
fn cmd_bind(args: &Args) -> Result<bool, String> {
    let work = PathBuf::from(args.positional.first().ok_or("missing <work dir>")?)
        .canonicalize()
        .map_err(|e| format!("work folder: {e}"))?;
    let mut job = Job::load(&work)?;
    job.repeat = args.number("repeat", job.repeat)?.max(1);
    let python = job.language == "python";
    let short = job.unit.rsplit("::").next().unwrap_or("port");
    let name = args.get("name").map(str::to_string).unwrap_or(if python {
        format!("{}_rs", slug(short).replace('-', "_"))
    } else {
        format!("{}-rs", slug(short))
    });
    let allowed = if python { '_' } else { '-' };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == allowed) {
        return Err(format!("\"{name}\" is not a usable module name"));
    }
    let io = |e: std::io::Error| e.to_string();
    let runtime = job.reference()[0].clone();
    let dir = work.join(if python { "python" } else { "node" });
    std::fs::create_dir_all(dir.join("src")).map_err(io)?;
    let (manifest, build, lib) =
        if python { (BIND_CARGO, BIND_BUILD, BIND_LIB) } else { (NODE_CARGO, NODE_BUILD, NODE_LIB) };
    std::fs::write(dir.join("Cargo.toml"), manifest).map_err(io)?;
    std::fs::write(dir.join("build.rs"), build).map_err(io)?;
    std::fs::write(dir.join("src/lib.rs"), lib).map_err(io)?;
    print!("Building the {} module {name}... ", if python { "Python" } else { "Node" });
    flush();
    let output = Command::new(std::env::var("CARGO").unwrap_or("cargo".to_string()))
        .args(["build", "--release"])
        .current_dir(&dir)
        .env("PYO3_PYTHON", &runtime)
        .env("PYO3_USE_ABI3_FORWARD_COMPATIBILITY", "1")
        .output()
        .map_err(|e| format!("could not run cargo: {e}"))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = text.lines().collect();
        return Err(format!("the module did not build:\n{}", lines[lines.len().saturating_sub(40)..].join("\n")));
    }
    let stem = if python { "_native" } else { "native" };
    let built = [format!("lib{stem}.dylib"), format!("lib{stem}.so"), format!("{stem}.dll")]
        .iter()
        .map(|file| dir.join("target/release").join(file))
        .find(|path| path.exists())
        .ok_or("cargo built no library")?;

    // The same harness as the original's, with an adapter that calls the module.
    let harness = if python {
        let package = dir.join(&name);
        std::fs::create_dir_all(&package).map_err(io)?;
        std::fs::write(package.join("__init__.py"), BIND_INIT.replace("__UNIT__", &job.unit)).map_err(io)?;
        let file = if built.extension().is_some_and(|e| e == "dll") { "_native.pyd" } else { "_native.abi3.so" };
        std::fs::copy(&built, package.join(file)).map_err(io)?;
        let repo = job.repo.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        std::fs::write(dir.join("harness.py"), HARNESS_PY.replace("__REPO__", &repo)).map_err(io)?;
        std::fs::write(dir.join("adapter.py"), format!("# Written by `migrate`.\nfrom {name} import call\n"))
            .map_err(io)?;
        "harness.py"
    } else {
        std::fs::copy(&built, dir.join("native.node")).map_err(io)?;
        std::fs::write(dir.join("index.mjs"), NODE_INDEX.replace("__UNIT__", &job.unit)).map_err(io)?;
        let package = json!({"name": name, "version": "0.1.0", "type": "module", "main": "index.mjs"});
        std::fs::write(dir.join("package.json"), serde_json::to_string_pretty(&package).unwrap()).map_err(io)?;
        std::fs::write(dir.join("harness.mjs"), HARNESS_MJS).map_err(io)?;
        std::fs::write(dir.join("adapter.mjs"), "// Written by `migrate`.\nexport { call } from \"./index.mjs\";\n")
            .map_err(io)?;
        "harness.mjs"
    };
    println!("done");
    job.write_harnesses()?;
    let outcome = parity::compare(&parity::Gate {
        reference: &job.reference(),
        reference_cwd: &work,
        port: &[runtime, harness.to_string()],
        port_cwd: &dir,
        cases: &work.join("cases.jsonl"),
        scratch: &dir,
        repeat: job.repeat,
        numbers: parity::Numbers { int_equals_float: !python, tolerance: job.tolerance },
    })?;
    std::fs::write(dir.join("bind.json"), serde_json::to_string_pretty(&outcome.to_json()).unwrap()).map_err(io)?;
    if !outcome.passed() {
        println!(
            "FAILED  through the module, {} of {} cases match the original:\n{}",
            outcome.matching,
            outcome.cases,
            differences(&outcome)
        );
        return Ok(false);
    }
    print!("{}", summary(&outcome).replace("  Rust    ", "  Module  "));
    let (from, many, usage) = if python {
        ("Python", "call_many(cases)", format!("PYTHONPATH={} python3 -c 'from {name} import call'", dir.display()))
    } else {
        ("Node", "callMany(items)", format!("import {{ call }} from \"{}\"", dir.join("index.mjs").display()))
    };
    println!(
        "  Timed from {from}, one call per case, so this includes converting each case and result\n  between {from} and Rust values. {many} does a whole list in one crossing.\n\n  Use it:  {usage}"
    );
    Ok(true)
}

fn cmd_verify(args: &Args) -> Result<bool, String> {
    let work = PathBuf::from(args.positional.first().ok_or("missing <work dir>")?)
        .canonicalize()
        .map_err(|e| format!("work folder: {e}"))?;
    let mut job = Job::load(&work)?;
    job.repeat = args.number("repeat", job.repeat)?.max(1);
    match job.gate() {
        Ok(outcome) => {
            print!("{}", summary(&outcome));
            Ok(true)
        }
        Err(problem) => {
            println!("FAILED\n{problem}");
            Ok(false)
        }
    }
}

fn on_path(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

/// The agent used when none is named: the built-in one if it has a key, then
/// whichever CLI is installed.
fn available_agent() -> Option<String> {
    let set = |name: &str| std::env::var(name).is_ok_and(|v| !v.is_empty());
    if set("FIREWORKS_API_KEY") {
        return Some("fireworks".to_string());
    }
    if set("AGENT_COMMAND") {
        return Some("custom".to_string());
    }
    ["claude", "codex", "droid"].into_iter().find(|cli| on_path(cli)).map(str::to_string)
}

/// Says what is installed and what each missing piece is needed for.
fn cmd_doctor() -> bool {
    let set = |name: &str| std::env::var(name).is_ok_and(|v| !v.is_empty());
    let mut ready = true;
    let mut line = |ok: bool, required: bool, what: &str, note: &str| {
        ready &= ok || !required;
        println!(
            "  {}  {what:<22} {}",
            if ok {
                "ok     "
            } else if required {
                "MISSING"
            } else {
                "absent "
            },
            if ok { "" } else { note }
        );
    };
    println!("Needed for every port:");
    line(on_path("cargo"), true, "cargo", "install Rust from https://rustup.rs");
    println!("Needed for the source language:");
    line(on_path("python3"), false, "python3", "needed to port Python");
    line(on_path("node"), false, "node", "needed to port JavaScript/TypeScript");
    println!("Coding agents (one is enough):");
    line(set("FIREWORKS_API_KEY"), false, "FIREWORKS_API_KEY", "--agent fireworks (built in, no CLI needed)");
    line(set("AGENT_COMMAND"), false, "AGENT_COMMAND", "--agent custom");
    line(on_path("claude"), false, "claude", "--agent claude");
    line(on_path("codex"), false, "codex", "--agent codex");
    line(on_path("droid"), false, "droid", "--agent droid");
    match available_agent() {
        Some(agent) => println!("Without --agent, ports use: {agent}"),
        None => {
            ready = false;
            println!("No coding agent is available, so `migrate port` cannot run yet.");
        }
    }
    ready
}

fn summary(outcome: &parity::Outcome) -> String {
    let per = |ns: f64| ns / outcome.cases as f64;
    format!(
        "PASSED  {matching} of {cases} cases give the same result ({raising} of them raise the same error)\n  Original  {reference:>10.3} ms   {reference_per:>9.0} ns per call\n  Rust      {port:>10.3} ms   {port_per:>9.0} ns per call\n  Speedup   {speedup}  (median of at least {repeat} runs, calls only)\n",
        matching = outcome.matching,
        cases = outcome.cases,
        raising = outcome.errors_expected,
        reference = outcome.reference_ns / 1e6,
        reference_per = per(outcome.reference_ns),
        port = outcome.port_ns / 1e6,
        port_per = per(outcome.port_ns),
        speedup = if outcome.speedup() >= 1.0 {
            format!("{:.1}x", outcome.speedup())
        } else {
            format!("{:.1}x slower", 1.0 / outcome.speedup())
        },
        repeat = outcome.repeat,
    ) + &outcome
        .held_out
        .map(|(cases, matching)| {
            format!("  Unseen    {matching} of {cases} extra cases the agent never saw also match\n")
        })
        .unwrap_or_default()
        + &report::coverage_total(&outcome.to_json())
            .map(|(executed, lines)| {
                format!(
                    "  Coverage  the cases execute {executed} of {lines} lines of the original ({:.0}%)\n",
                    100.0 * executed as f64 / lines.max(1) as f64
                )
            })
            .unwrap_or_default()
}

fn plural(count: usize, noun: &str) -> String {
    match (count, noun.strip_suffix('y')) {
        (1, _) => format!("1 {noun}"),
        (_, Some(stem)) => format!("{count} {stem}ies"),
        _ => format!("{count} {noun}s"),
    }
}

fn duration(seconds: f64) -> String {
    if seconds < 60.0 {
        format!("{seconds:.0} s")
    } else {
        format!("{} min {:.0} s", (seconds / 60.0) as u64, seconds % 60.0)
    }
}

fn first_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = lines[..lines.len().min(count)].join("\n");
    if lines.len() > count {
        out.push_str(&format!("\n... {} more lines in result.json", lines.len() - count));
    }
    out
}

fn indent(text: &str) -> String {
    text.lines().map(|line| format!("    {line}")).collect::<Vec<_>>().join("\n")
}

/// What the agent has written so far: cases, and Rust lines outside the
/// runner the tool owns.
fn progress(work: &Path) -> String {
    let lines = |path: &Path| std::fs::read_to_string(path).map_or(0, |text| text.lines().count());
    fn rust(dir: &Path, lines: &dyn Fn(&Path) -> usize) -> (usize, usize) {
        let mut total = (0, 0);
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() && entry.file_name() != "bin" {
                let inner = rust(&path, lines);
                total = (total.0 + inner.0, total.1 + inner.1);
            } else if path.extension().is_some_and(|e| e == "rs") {
                total = (total.0 + 1, total.1 + lines(&path));
            }
        }
        total
    }
    let (files, code) = rust(&work.join("rust/src"), &lines);
    format!(
        "{} written, {code} lines of Rust in {}",
        plural(lines(&work.join("cases.jsonl")), "case"),
        plural(files, "file")
    )
}

/// Runs `task`, printing what is in the work folder every 30 seconds.
fn with_progress<T>(work: &Path, task: impl FnOnce() -> T) -> T {
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let started = std::time::Instant::now();
            let mut reported = 0;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(200));
                let periods = started.elapsed().as_secs() / 30;
                if periods > reported {
                    reported = periods;
                    println!("      {:>7}  {}", duration(started.elapsed().as_secs_f64()), progress(work));
                }
            }
        });
        let result = task();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        result
    })
}

fn flush() {
    use std::io::Write;
    let _ = std::io::stdout().flush();
}

const USAGE: &str = "usage:
  migrate candidates <repo> [--top N] [--json] [--language python|javascript|typescript]
  migrate port <repo> [--unit NAME] [--agent fireworks|claude|codex|droid|custom] [--model M[,M2...]]
               [--work DIR] [--attempts N] [--timeout MINUTES] [--repeat N]
               [--min-cases N] [--held-out N] [--target-speedup X] [--tolerance T]
  migrate batch <repo> [--top N] [--jobs J] [--out DIR] [any option of port]
  migrate bind <work dir> [--name MODULE] [--repeat N]
  migrate verify <work dir> [--repeat N]
  migrate doctor";

fn main() -> ExitCode {
    let mut raw = std::env::args().skip(1);
    let command = raw.next().unwrap_or_default();
    let outcome = Args::parse(raw, &["--json"]).and_then(|args| match command.as_str() {
        "candidates" => cmd_candidates(&args),
        "port" => cmd_port(&args),
        "verify" => cmd_verify(&args),
        "bind" => cmd_bind(&args),
        "batch" => cmd_batch(&args),
        "doctor" => Ok(cmd_doctor()),
        "" | "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(true)
        }
        other => Err(format!("unknown command \"{other}\"\n{USAGE}")),
    });
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}
