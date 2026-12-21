//! A small built-in coding agent for models served by Fireworks AI, or any
//! other OpenAI-compatible chat completions endpoint. The model works through
//! four tools (read, write, list, run a command) confined to the work folder.
//!
//!   FIREWORKS_API_KEY   required
//!   FIREWORKS_BASE_URL  default https://api.fireworks.ai/inference/v1
//!   FIREWORKS_MODEL     default DEFAULT_MODEL, overridden by --model

use std::fs::File;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const DEFAULT_BASE_URL: &str = "https://api.fireworks.ai/inference/v1";
pub const DEFAULT_MODEL: &str = "accounts/fireworks/routers/deepseek-v4p1-flash-1017-ultrafast";
const MAX_TURNS: usize = 200;
const MAX_TOOL_OUTPUT: usize = 16_000;
const COMMAND_SECONDS: u64 = 600;

const SYSTEM: &str = "You are a coding agent working in a folder on the user's machine. Use the tools to read and \
write files and to run shell commands. Relative paths are relative to the work folder. Work in small steps, run \
the build and tests yourself, and fix what fails. When the task is finished, reply with a short summary and no \
tool call.";

fn tools() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"type": "function", "function": {"name": name, "description": description,
            "parameters": {"type": "object", "properties": properties, "required": required}}})
    };
    json!([
        tool(
            "read_file",
            "Read a text file. Optionally a 1-based inclusive line range.",
            json!({"path": {"type": "string"}, "start": {"type": "integer"}, "end": {"type": "integer"}}),
            &["path"]
        ),
        tool(
            "write_file",
            "Create or replace a file with the given content. Parent folders are created.",
            json!({"path": {"type": "string"}, "content": {"type": "string"}}),
            &["path", "content"]
        ),
        tool(
            "replace_in_file",
            "Replace one exact occurrence of `old` with `new` in a file.",
            json!({"path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}}),
            &["path", "old", "new"]
        ),
        tool("list_dir", "List a folder.", json!({"path": {"type": "string"}}), &["path"]),
        tool(
            "run",
            "Run a shell command in the work folder and return its exit code and output.",
            json!({"command": {"type": "string"}}),
            &["command"]
        ),
    ])
}

/// What the agent may touch: the work folder to write, plus folders it may only read.
pub struct Sandbox {
    pub workdir: PathBuf,
    pub read_only: Vec<PathBuf>,
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl Sandbox {
    fn resolve(&self, path: &str, write: bool) -> Result<PathBuf, String> {
        let full = normalize(&self.workdir.join(path));
        if full.starts_with(&self.workdir) || (!write && self.read_only.iter().any(|root| full.starts_with(root))) {
            Ok(full)
        } else if write {
            Err(format!("{path} is outside the work folder; only files under it may be written"))
        } else {
            Err(format!("{path} is outside the folders you may read"))
        }
    }

    pub fn call(&self, name: &str, args: &Value) -> String {
        let text = |key: &str| args[key].as_str().unwrap_or("");
        let result = match name {
            "read_file" => self.resolve(text("path"), false).and_then(|path| {
                let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                let start = args["start"].as_u64().unwrap_or(1).max(1) as usize;
                let end = args["end"].as_u64().map_or(usize::MAX, |e| e as usize);
                Ok(content.lines().skip(start - 1).take(end.saturating_sub(start - 1)).collect::<Vec<_>>().join("\n"))
            }),
            "write_file" => self.resolve(text("path"), true).and_then(|path| {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, text("content")).map_err(|e| e.to_string())?;
                Ok(format!("wrote {} bytes", text("content").len()))
            }),
            "replace_in_file" => self.resolve(text("path"), true).and_then(|path| {
                let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                match content.matches(text("old")).count() {
                    1 => std::fs::write(&path, content.replacen(text("old"), text("new"), 1))
                        .map(|_| "replaced".to_string())
                        .map_err(|e| e.to_string()),
                    0 => Err("`old` was not found; read the file again".to_string()),
                    n => Err(format!("`old` occurs {n} times; include more context")),
                }
            }),
            "list_dir" => {
                self.resolve(if text("path").is_empty() { "." } else { text("path") }, false).and_then(|path| {
                    let mut names: Vec<String> = std::fs::read_dir(&path)
                        .map_err(|e| e.to_string())?
                        .flatten()
                        .map(|e| {
                            let slash = if e.path().is_dir() { "/" } else { "" };
                            format!("{}{slash}", e.file_name().to_string_lossy())
                        })
                        .collect();
                    names.sort();
                    Ok(names.join("\n"))
                })
            }
            "run" => self.run(text("command")),
            other => Err(format!("unknown tool {other}")),
        };
        let mut out = result.unwrap_or_else(|e| format!("error: {e}"));
        if out.len() > MAX_TOOL_OUTPUT {
            let head: String = out.chars().take(MAX_TOOL_OUTPUT / 2).collect();
            let tail: String =
                out.chars().rev().take(MAX_TOOL_OUTPUT / 2).collect::<Vec<_>>().into_iter().rev().collect();
            out = format!("{head}\n... [{} characters omitted] ...\n{tail}", out.len() - MAX_TOOL_OUTPUT);
        }
        out
    }

    fn run(&self, command: &str) -> Result<String, String> {
        let log = self.workdir.join(".agent-command.log");
        let out = File::create(&log).map_err(|e| e.to_string())?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let mut child = Command::new("sh")
            .args(["-c", command])
            .current_dir(&self.workdir)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break format!("exit code {}", status.code().unwrap_or(-1));
            }
            if started.elapsed() > Duration::from_secs(COMMAND_SECONDS) {
                let _ = child.kill();
                let _ = child.wait();
                break format!("killed after {COMMAND_SECONDS} s");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let output = std::fs::read(&log).unwrap_or_default();
        let _ = std::fs::remove_file(&log);
        Ok(format!("{status}\n{}", String::from_utf8_lossy(&output)))
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

pub struct Run {
    pub finished: bool,
    pub timed_out: bool,
    pub tokens: (u64, u64),
}

/// Runs the loop until the model stops calling tools.
pub fn run(
    prompt: &str,
    workdir: &Path,
    log: &Path,
    model: Option<&str>,
    timeout: Duration,
    read_roots: &[PathBuf],
) -> Result<Run, String> {
    let key = env("FIREWORKS_API_KEY").ok_or("--agent fireworks needs FIREWORKS_API_KEY in the environment")?;
    let base = env("FIREWORKS_BASE_URL").unwrap_or(DEFAULT_BASE_URL.to_string());
    let model = model.map(str::to_string).or(env("FIREWORKS_MODEL")).unwrap_or(DEFAULT_MODEL.to_string());
    let sandbox = Sandbox { workdir: normalize(workdir), read_only: read_roots.to_vec() };
    let mut log = File::create(log).map_err(|e| e.to_string())?;
    let mut messages = vec![json!({"role": "system", "content": SYSTEM}), json!({"role": "user", "content": prompt})];
    let started = Instant::now();
    let http = ureq::AgentBuilder::new().timeout(Duration::from_secs(600)).build();
    let (mut tokens_in, mut tokens_out) = (0u64, 0u64);

    for turn in 1..=MAX_TURNS {
        if started.elapsed() > timeout {
            let _ = writeln!(log, "[agent] time limit reached after {turn} turns");
            return Ok(Run { finished: false, timed_out: true, tokens: (tokens_in, tokens_out) });
        }
        let body =
            json!({"model": model, "messages": messages, "tools": tools(), "temperature": 0.2, "max_tokens": 16384});
        let mut attempt = 0;
        let response: Value = loop {
            attempt += 1;
            match http
                .post(&format!("{}/chat/completions", base.trim_end_matches('/')))
                .set("Authorization", &format!("Bearer {key}"))
                .send_json(&body)
            {
                Ok(response) => break response.into_json().map_err(|e| format!("unreadable model response: {e}"))?,
                Err(ureq::Error::Status(code, response)) if attempt < 5 && (code == 429 || code >= 500) => {
                    let _ = writeln!(
                        log,
                        "[agent] HTTP {code} from the model, retrying: {}",
                        response.into_string().unwrap_or_default()
                    );
                    std::thread::sleep(Duration::from_secs(2u64.pow(attempt)));
                }
                Err(ureq::Error::Status(code, response)) => {
                    return Err(format!(
                        "the model endpoint returned HTTP {code}: {}",
                        response.into_string().unwrap_or_default()
                    ));
                }
                Err(error) if attempt < 5 => {
                    let _ = writeln!(log, "[agent] {error}, retrying");
                    std::thread::sleep(Duration::from_secs(2u64.pow(attempt)));
                }
                Err(error) => return Err(format!("could not reach the model endpoint {base}: {error}")),
            }
        };
        tokens_in += response["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
        tokens_out += response["usage"]["completion_tokens"].as_u64().unwrap_or(0);
        let message = response["choices"][0]["message"].clone();
        if message.is_null() {
            return Err(format!("the model response has no message: {response}"));
        }
        if let Some(text) = message["content"].as_str().filter(|t| !t.is_empty()) {
            let _ = writeln!(log, "[model] {text}");
        }
        let calls = message["tool_calls"].as_array().cloned().unwrap_or_default();
        messages.push(json!({
            "role": "assistant",
            "content": message["content"].as_str().unwrap_or(""),
            "tool_calls": if calls.is_empty() { Value::Null } else { Value::Array(calls.clone()) },
        }));
        if calls.is_empty() {
            let _ = writeln!(
                log,
                "[agent] finished in {turn} turns, {tokens_in} prompt and {tokens_out} completion tokens"
            );
            return Ok(Run { finished: true, timed_out: false, tokens: (tokens_in, tokens_out) });
        }
        for call in calls {
            let name = call["function"]["name"].as_str().unwrap_or("");
            let raw = call["function"]["arguments"].as_str().unwrap_or("{}");
            let output = match serde_json::from_str::<Value>(raw) {
                Ok(args) => {
                    let shown = args["path"].as_str().or(args["command"].as_str()).unwrap_or("");
                    let _ = writeln!(log, "[tool] {name} {shown}");
                    sandbox.call(name, &args)
                }
                Err(error) => format!("error: the arguments are not valid JSON ({error}); call the tool again"),
            };
            messages.push(json!({"role": "tool", "tool_call_id": call["id"], "content": output}));
        }
    }
    let _ = writeln!(log, "[agent] stopped after {MAX_TURNS} turns");
    Ok(Run { finished: false, timed_out: false, tokens: (tokens_in, tokens_out) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_stay_inside_the_work_folder() {
        let dir = std::env::temp_dir().join(format!("migrate-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("work")).unwrap();
        std::fs::create_dir_all(dir.join("source")).unwrap();
        std::fs::write(dir.join("source/a.py"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(dir.join("secret"), "no").unwrap();
        let sandbox = Sandbox { workdir: dir.join("work"), read_only: vec![dir.join("source")] };

        assert_eq!(sandbox.call("write_file", &json!({"path": "src/lib.rs", "content": "fn a() {}"})), "wrote 9 bytes");
        assert_eq!(
            sandbox.call("replace_in_file", &json!({"path": "src/lib.rs", "old": "a()", "new": "b()"})),
            "replaced"
        );
        assert_eq!(sandbox.call("read_file", &json!({"path": "src/lib.rs"})), "fn b() {}");
        assert_eq!(sandbox.call("read_file", &json!({"path": "../source/a.py", "start": 2, "end": 3})), "two\nthree");
        assert!(sandbox.call("write_file", &json!({"path": "../source/a.py", "content": "x"})).starts_with("error"));
        assert!(sandbox.call("read_file", &json!({"path": "../secret"})).starts_with("error"));
        assert_eq!(sandbox.call("list_dir", &json!({"path": "."})), "src/");
        assert!(sandbox.call("run", &json!({"command": "echo hi; exit 3"})).starts_with("exit code 3\nhi"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
