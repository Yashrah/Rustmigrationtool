//! Runs `migrate port` end to end with a stand-in agent that installs a
//! prepared port. Needs python3 and cargo on PATH.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn work(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("migrate-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn port(work: &Path, agent: &str, extra: &[&str], env: &[(&str, String)]) -> (bool, Value) {
    port_unit("py-repo", "fit_within", work, agent, extra, env)
}

fn port_unit(
    repo: &str,
    unit: &str,
    work: &Path,
    agent: &str,
    extra: &[&str],
    env: &[(&str, String)],
) -> (bool, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_migrate"));
    command
        .arg("port")
        .arg(fixtures().join(repo))
        .args(["--unit", unit, "--agent", agent, "--work"])
        .arg(work)
        .args(extra);
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("migrate runs");
    let result = std::fs::read_to_string(work.join("result.json")).unwrap_or_else(|_| {
        panic!(
            "no result.json\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.success(), serde_json::from_str(&result).unwrap())
}

fn agent_command() -> String {
    serde_json::to_string(&[fixtures().join("canned/agent.sh")]).unwrap()
}

#[test]
fn a_rejected_port_goes_back_to_the_agent() {
    let work = work("retry");
    let env = [("AGENT_COMMAND", agent_command()), ("BREAK_FIRST", "1".to_string())];
    let (ok, result) = port(&work, "custom", &["--model", "small, large"], &env);
    assert!(ok);
    assert_eq!(result["passed"], true);
    let attempts = result["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(
        (&attempts[0]["model"], &attempts[1]["model"]),
        (&serde_json::json!("small"), &serde_json::json!("large"))
    );
    assert!(attempts[0]["problem"].as_str().unwrap().contains("cases match the original"));
    assert_eq!(attempts[1]["result"]["matching"], attempts[1]["result"]["cases"]);
    assert_eq!(result["result"]["cases"], 405);
    // The canned cases never push a size above the box, so clamp's upper branch is not run.
    assert_eq!(result["result"]["coverage"][0]["id"], "geo/scale.py::clamp");
    assert_eq!(result["result"]["coverage"][0]["missed"], serde_json::json!([6]));
    assert_eq!(result["result"]["coverage"][1]["missed"], serde_json::json!([]));
    assert_eq!(result["result"]["casesRaisingInReference"], 2);
    assert_eq!(result["result"]["heldOut"]["cases"], 200);
    assert_eq!(result["result"]["heldOut"]["matching"], 200);
    assert!(result["result"]["speedup"].as_f64().unwrap() > 1.0);
    assert!(std::fs::read_to_string(work.join("report.html")).unwrap().contains("405 / 405"));
    // The second prompt carried the differing cases back.
    assert!(std::fs::read_to_string(work.join("agent-2.prompt.md")).unwrap().contains("previous attempt was rejected"));

    let verify = Command::new(env!("CARGO_BIN_EXE_migrate")).arg("verify").arg(&work).output().unwrap();
    assert!(verify.status.success());
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_port_that_never_matches_fails() {
    let work = work("fail");
    // `true` writes nothing, so there are no cases to check.
    let (ok, result) = port(&work, "custom", &["--attempts", "1"], &[("AGENT_COMMAND", "[\"true\"]".to_string())]);
    assert!(!ok);
    assert_eq!(result["passed"], false);
    assert!(result["attempts"][0]["problem"].as_str().unwrap().contains("cases.jsonl is missing"));
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn the_fireworks_agent_works_through_tool_calls() {
    let work = work("fireworks");
    let script = fixtures().join("canned/agent.sh");
    let mut server = Command::new("python3")
        .arg(fixtures().join("canned/mock_model.py"))
        .arg("test-model")
        .arg(format!("sh {} < /dev/null", script.display()))
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 runs");
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let env = [
        ("FIREWORKS_API_KEY", "test-key".to_string()),
        ("FIREWORKS_BASE_URL", format!("http://127.0.0.1:{}/inference/v1", line.trim())),
    ];
    let (ok, result) = port(&work, "fireworks", &["--model", "test-model", "--attempts", "1"], &env);
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(ok, "{result}");
    assert_eq!(result["result"]["matching"], 405);
    let log = std::fs::read_to_string(work.join("agent-1.log")).unwrap();
    assert_eq!(result["attempts"][0]["tokens"]["prompt"], 20);
    assert!(std::fs::read_to_string(work.join("PORT_REPORT.md")).unwrap().contains("405 of 405"));
    assert!(log.contains("[tool] run") && log.contains("finished in 2 turns"), "{log}");

    // The finished port as a Python module, checked from Python. Building it
    // downloads PyO3 the first time.
    let bind = Command::new(env!("CARGO_BIN_EXE_migrate")).arg("bind").arg(&work).output().unwrap();
    let text = String::from_utf8_lossy(&bind.stdout);
    assert!(bind.status.success(), "{text}{}", String::from_utf8_lossy(&bind.stderr));
    assert!(text.contains("405 of 405 cases give the same result"), "{text}");
    let check = Command::new("python3")
        .args(["-c", "from fit_within_rs import call\nassert call([200, 100, 50, 50]) == [50, 25]\ntry:\n    call([0, 1, 5, 5])\nexcept ValueError:\n    print('raised')"])
        .env("PYTHONPATH", work.join("python"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&check.stdout).trim(), "raised", "{}", String::from_utf8_lossy(&check.stderr));
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_typescript_unit_is_checked_and_its_unrun_lines_listed() {
    let work = work("ts");
    let command = serde_json::to_string(&[fixtures().join("canned-ts/agent.sh")]).unwrap();
    let (ok, result) =
        port_unit("ts-repo", "wrapAngle", &work, "custom", &["--attempts", "1"], &[("AGENT_COMMAND", command)]);
    assert!(ok, "{result}");
    assert_eq!(result["language"], "typescript");
    // Floats must survive the trip through JSON exactly, or the remainders differ in the last digits.
    assert_eq!(result["result"]["matching"], 306);
    assert_eq!(result["result"]["heldOut"]["matching"], 200);
    // No case is a string, so that branch (lines 9 and 10) never runs.
    assert_eq!(
        result["result"]["coverage"],
        serde_json::json!([{"id": "src/angle.ts::wrapAngle", "lines": 10, "executed": 8, "missed": [9, 10]}])
    );

    // The finished port as a Node module, checked from Node. Building it
    // downloads napi-rs the first time.
    let bind = Command::new(env!("CARGO_BIN_EXE_migrate")).arg("bind").arg(&work).output().unwrap();
    let text = String::from_utf8_lossy(&bind.stdout);
    assert!(bind.status.success(), "{text}{}", String::from_utf8_lossy(&bind.stderr));
    assert!(text.contains("306 of 306 cases give the same result"), "{text}");
    let script = "import('./index.mjs').then((m) => { try { m.call(null) } catch (e) { console.log(e instanceof RangeError, m.call(725.5).degrees) } })";
    let check = Command::new("node").args(["-e", script]).current_dir(work.join("node")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&check.stdout).trim(), "true 5.5", "{}", String::from_utf8_lossy(&check.stderr));
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_javascript_unit_is_checked_through_node() {
    let work = work("js");
    let command = serde_json::to_string(&[fixtures().join("canned-js/agent.sh")]).unwrap();
    let (ok, result) =
        port_unit("js-repo", "fnv1a", &work, "custom", &["--attempts", "1"], &[("AGENT_COMMAND", command)]);
    assert!(ok, "{result}");
    assert_eq!(result["language"], "javascript");
    assert_eq!(
        result["result"]["coverage"],
        serde_json::json!([{"id": "src/hash.js::fnv1a", "lines": 9, "executed": 9, "missed": []}])
    );
    assert_eq!(result["result"]["matching"], 306);
    assert_eq!(result["result"]["casesRaisingInReference"], 2);
    assert_eq!(result["result"]["heldOut"]["cases"], 200);
    assert_eq!(result["result"]["heldOut"]["matching"], 200);
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_port_fitted_to_the_listed_cases_fails_on_unseen_ones() {
    let work = work("overfit");
    let command = serde_json::to_string(&[fixtures().join("canned-js/overfit.sh")]).unwrap();
    let env = [("AGENT_COMMAND", command)];
    let (ok, result) = port_unit("js-repo", "fnv1a", &work, "custom", &["--attempts", "1"], &env);
    assert!(!ok, "{result}");
    let problem = result["attempts"][0]["problem"].as_str().unwrap();
    assert!(problem.contains("All 306 cases in cases.jsonl match"), "{problem}");
    assert!(problem.contains("inputs you have not seen"), "{problem}");
    // The same port is accepted when the unseen cases are switched off.
    let (ok, result) = port_unit("js-repo", "fnv1a", &work, "custom", &["--attempts", "1", "--held-out", "0"], &env);
    assert!(ok, "{result}");
    assert!(result["result"]["heldOut"].is_null());
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn batch_ports_the_top_candidates_and_lists_them() {
    let out = work("batch");
    let agent = serde_json::to_string(&[fixtures().join("canned-js/agent.sh")]).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_migrate"))
        .arg("batch")
        .arg(fixtures().join("js-repo"))
        .args(["--top", "3", "--agent", "custom", "--attempts", "1", "--out"])
        .arg(&out)
        .env("AGENT_COMMAND", agent)
        .output()
        .unwrap();
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stdout));
    let summary: Value = serde_json::from_str(&std::fs::read_to_string(out.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary.as_array().unwrap().len(), 1, "js-repo has one unit");
    assert_eq!(summary[0]["passed"], true);
    let page = std::fs::read_to_string(out.join("index.html")).unwrap();
    assert!(page.contains("src-hash-js-fnv1a/report.html"), "{page}");
    std::fs::remove_dir_all(&out).unwrap();
}
