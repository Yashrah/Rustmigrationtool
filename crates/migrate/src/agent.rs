//! Runs one prompt through a coding agent, with a time limit.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Agent {
    pub name: String,
    pub model: Option<String>,
    pub timeout: Duration,
    /// Folders outside the work folder the agent may read (the source checkout).
    pub read_roots: Vec<std::path::PathBuf>,
}

pub struct Finished {
    pub seconds: f64,
    pub timed_out: bool,
    pub success: bool,
    /// Prompt and completion tokens, when the agent reports them.
    pub tokens: Option<(u64, u64)>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Agent {
    /// Program, arguments, and whether the prompt goes on standard input.
    fn invocation(&self, prompt_file: &Path, workdir: &Path) -> Result<(String, Vec<String>, bool), String> {
        let s = |v: &str| v.to_string();
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let model = self.model.clone();
        Ok(match self.name.as_str() {
            "droid" => {
                let mut args = vec![s("exec"), s("--auto"), env("DROID_AUTO").unwrap_or(s("medium"))];
                if let Some(model) = model {
                    args.extend([s("-m"), model]);
                }
                args.extend([s("--cwd"), path(workdir), s("-f"), path(prompt_file)]);
                (env("DROID_CLI").unwrap_or(s("droid")), args, false)
            }
            "claude" => {
                let mut args = vec![s("-p"), s("--permission-mode"), s("bypassPermissions")];
                if let Some(model) = model {
                    args.extend([s("--model"), model]);
                }
                (env("CLAUDE_CLI").unwrap_or(s("claude")), args, true)
            }
            "codex" => {
                let mut args = vec![s("exec"), s("--skip-git-repo-check"), s("-C"), path(workdir)];
                args.extend([s("--sandbox"), s("workspace-write")]);
                args.extend([s("-c"), s("sandbox_workspace_write.network_access=true")]);
                if let Some(model) = model {
                    args.extend([s("-m"), model]);
                }
                args.push(s("-"));
                (env("CODEX_CLI").unwrap_or(s("codex")), args, true)
            }
            "custom" => {
                let command: Vec<String> = env("AGENT_COMMAND")
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .filter(|c: &Vec<String>| !c.is_empty())
                    .ok_or("--agent custom needs AGENT_COMMAND as a JSON array, e.g. [\"my-agent\",\"run\"]")?;
                (command[0].clone(), command[1..].to_vec(), true)
            }
            other => return Err(format!("unknown agent \"{other}\"; use fireworks, claude, codex, droid or custom")),
        })
    }

    /// Runs the agent in `workdir` with the prompt, writing its output to `log`.
    pub fn run(&self, prompt: &str, workdir: &Path, log: &Path) -> Result<Finished, String> {
        let prompt_file = log.with_extension("prompt.md");
        std::fs::write(&prompt_file, prompt).map_err(|e| e.to_string())?;
        let started = Instant::now();
        if self.name == "fireworks" {
            let outcome =
                crate::fireworks::run(prompt, workdir, log, self.model.as_deref(), self.timeout, &self.read_roots);
            return outcome.map(|run| Finished {
                seconds: started.elapsed().as_secs_f64(),
                timed_out: run.timed_out,
                success: run.finished,
                tokens: Some(run.tokens),
            });
        }
        let (program, args, stdin) = self.invocation(&prompt_file, workdir)?;
        let out = File::create(log).map_err(|e| e.to_string())?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let mut child = Command::new(&program)
            .args(&args)
            .current_dir(workdir)
            .stdin(if stdin { Stdio::piped() } else { Stdio::null() })
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|e| format!("could not start the {} agent (`{program}`): {e}", self.name))?;
        if let Some(mut pipe) = child.stdin.take() {
            let text = prompt.to_string();
            std::thread::spawn(move || {
                let _ = pipe.write_all(text.as_bytes());
            });
        }
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return Ok(Finished {
                    seconds: started.elapsed().as_secs_f64(),
                    timed_out: false,
                    success: status.success(),
                    tokens: None,
                });
            }
            if started.elapsed() > self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Finished {
                    seconds: started.elapsed().as_secs_f64(),
                    timed_out: true,
                    success: false,
                    tokens: None,
                });
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
