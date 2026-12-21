import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");

// Droid loads .factory/ itself; other agents are told where the same guidance lives.
const guidance = `Project guidance for this task is in files, read them before you start:
- Porting rules: ${join(root, ".factory/skills/port-to-rust/SKILL.md")}
- Parity review checklist: ${join(root, ".factory/droids/parity-reviewer.md")}
Where the task mentions the parity-reviewer droid, do that review yourself as a separate pass.

`;

/**
 * The command that runs one prompt through the coding agent chosen by AGENT.
 * Each CLI authenticates from its own login or API key in the environment.
 */
export function agentInvocation({ promptFile, workdir, readOnly = false, env = process.env }) {
  const agent = env.AGENT || "droid";
  const model = env.AGENT_MODEL || (agent === "droid" ? env.DROID_MODEL : "");
  const prompt = () => guidance + readFileSync(promptFile, "utf8");
  if (agent === "droid") {
    const args = ["exec", "--auto", readOnly ? "low" : env.DROID_AUTO || "medium"];
    if (model && !readOnly) args.push("-m", model);
    return {
      program: env.DROID_CLI || "droid",
      args: [...args, "--cwd", workdir, "-f", promptFile],
    };
  }
  if (agent === "claude") {
    const args = ["-p", "--permission-mode", readOnly ? "plan" : "bypassPermissions"];
    if (model) args.push("--model", model);
    return { program: env.CLAUDE_CLI || "claude", args, input: prompt() };
  }
  if (agent === "codex") {
    const args = ["exec", "--skip-git-repo-check", "-C", workdir];
    if (readOnly) args.push("--sandbox", "read-only");
    else
      args.push(
        "--sandbox",
        "workspace-write",
        "-c",
        "sandbox_workspace_write.network_access=true",
      );
    if (model) args.push("-m", model);
    return { program: env.CODEX_CLI || "codex", args: [...args, "-"], input: prompt() };
  }
  if (agent === "custom") {
    let command;
    try {
      command = JSON.parse(env.AGENT_COMMAND || "");
    } catch {
      command = null;
    }
    if (!Array.isArray(command) || !command.length || command.some((c) => typeof c !== "string"))
      throw new Error('AGENT=custom needs AGENT_COMMAND as a JSON array, e.g. ["my-agent","run"]');
    return { program: command[0], args: command.slice(1), input: prompt() };
  }
  throw new Error(`Unknown AGENT "${agent}"; use droid, claude, codex or custom`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [promptFile, workdir] = process.argv.slice(2);
  if (!promptFile || !workdir) {
    console.error("usage: agent.mjs <prompt-file> <workdir>");
    process.exit(2);
  }
  const { program, args, input } = agentInvocation({ promptFile, workdir });
  const result = spawnSync(program, args, {
    cwd: workdir,
    input,
    stdio: [input === undefined ? "inherit" : "pipe", "inherit", "inherit"],
  });
  if (result.error) console.error(`${program}: ${result.error.message}`);
  process.exit(result.status ?? 1);
}
