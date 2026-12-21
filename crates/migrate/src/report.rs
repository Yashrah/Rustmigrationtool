//! The result of a port as one self-contained HTML page.

use serde_json::Value;

use crate::candidates::Units;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn ms(value: &Value) -> String {
    let ms = value.as_f64().unwrap_or(0.0);
    if ms >= 100.0 { format!("{ms:.0} ms") } else { format!("{ms:.3} ms") }
}

const STYLE: &str = "body{font:15px/1.5 -apple-system,Segoe UI,sans-serif;max-width:860px;margin:40px auto;padding:0 20px;color:#1a1a1a}
h1{font-size:22px;margin:0 0 4px}h2{font-size:16px;margin:32px 0 8px}code{font:13px ui-monospace,Menlo,monospace}
.sub{color:#666}.verdict{display:inline-block;padding:2px 10px;border-radius:4px;font-weight:600;color:#fff}
.pass{background:#1a7f37}.fail{background:#c62828}
.cards{display:grid;grid-template-columns:repeat(3,1fr);gap:12px;margin:20px 0}
.card{border:1px solid #ddd;border-radius:6px;padding:12px 14px}.card b{display:block;font-size:26px}
.bar{height:22px;border-radius:3px;min-width:2px}.ref{background:#9aa5b1}.port{background:#d9642a}
table{border-collapse:collapse;width:100%}td,th{text-align:left;padding:5px 10px 5px 0;border-bottom:1px solid #eee;vertical-align:top}
pre{background:#f6f6f6;padding:10px;border-radius:4px;overflow:auto;font:12px ui-monospace,Menlo,monospace}";

pub fn html(result: &Value, units: &Units) -> String {
    let unit = result["unit"].as_str().unwrap_or("");
    let passed = result["passed"].as_bool().unwrap_or(false);
    let outcome = &result["result"];
    let mut page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Port of {0}</title><style>{STYLE}</style>\
         <h1><code>{0}</code> to Rust</h1><div class=\"sub\">{1} &middot; agent: {2}{3}</div>\
         <p><span class=\"verdict {4}\">{5}</span></p>",
        escape(unit),
        escape(result["repo"].as_str().unwrap_or("")),
        escape(result["agent"].as_str().unwrap_or("")),
        result["model"].as_str().map(|m| format!(" ({})", escape(m))).unwrap_or_default(),
        if passed { "pass" } else { "fail" },
        if passed { "Same behaviour on every case" } else { "No port was accepted" },
    );

    if passed {
        let reference = outcome["referenceMedianMs"].as_f64().unwrap_or(0.0);
        let port = outcome["portMedianMs"].as_f64().unwrap_or(0.0);
        let width = |value: f64| (value / reference.max(port).max(f64::MIN_POSITIVE) * 100.0).max(0.3);
        page.push_str(&format!(
            "<div class=\"cards\"><div class=\"card\"><b>{:.1}x</b>faster than the original</div>\
             <div class=\"card\"><b>{} / {}</b>cases give the same result</div>\
             <div class=\"card\"><b>{}</b>cases where both raise the same error</div>{}</div>\
             <h2>Time for all cases</h2><table>\
             <tr><td style=\"width:90px\">Original</td><td><div class=\"bar ref\" style=\"width:{:.2}%\"></div></td><td style=\"width:190px\">{} &middot; {:.0} ns per call</td></tr>\
             <tr><td>Rust</td><td><div class=\"bar port\" style=\"width:{:.2}%\"></div></td><td>{} &middot; {:.0} ns per call</td></tr></table>\
             <p class=\"sub\">Median of at least {} runs of the whole case list. Only the calls are timed: start-up, reading the cases and writing results are excluded. Both sides were run by <code>migrate</code>, not by the agent.</p>",
            outcome["speedup"].as_f64().unwrap_or(0.0),
            outcome["matching"],
            outcome["cases"],
            outcome["casesRaisingInReference"],
            held_out(outcome)
                .map(|(cases, matching)| format!(
                    "<div class=\"card\"><b>{matching} / {cases}</b>extra cases the agent never saw</div>"
                ))
                .unwrap_or_default(),
            width(reference),
            ms(&outcome["referenceMedianMs"]),
            outcome["referenceNsPerCase"].as_f64().unwrap_or(0.0),
            width(port),
            ms(&outcome["portMedianMs"]),
            outcome["portNsPerCase"].as_f64().unwrap_or(0.0),
            outcome["repeat"],
        ));
        if let Some(target) = result["targetSpeedup"].as_f64() {
            let reached = outcome["speedup"].as_f64().unwrap_or(0.0) >= target;
            page.push_str(&format!(
                "<p>Speed target {target}x: {}.</p>",
                if reached { "reached" } else { "not reached" }
            ));
        }
    }

    page.push_str(
        "<h2>What was ported</h2><table><tr><th>Unit</th><th>Where</th><th>Lines</th><th>Hazards found</th></tr>",
    );
    for id in result["closure"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let Some(u) = units.get(id) else { continue };
        let mut hazards: Vec<&str> =
            u["hazards"].as_array().into_iter().flatten().filter_map(|h| h["kind"].as_str()).collect();
        hazards.sort_unstable();
        hazards.dedup();
        page.push_str(&format!(
            "<tr><td><code>{}</code></td><td><code>{}:{}</code></td><td>{}</td><td>{}</td></tr>",
            escape(id.rsplit("::").next().unwrap_or(id)),
            escape(u["file"].as_str().unwrap_or("")),
            u["startLine"],
            u["lines"],
            escape(&hazards.join(", "))
        ));
    }
    page.push_str("</table><h2>Attempts</h2><table><tr><th>#</th><th>Step</th><th>Model</th><th>Agent time</th><th>Tokens</th><th>Check</th></tr>");
    for attempt in result["attempts"].as_array().into_iter().flatten() {
        let check = match attempt["result"]["speedup"].as_f64() {
            Some(speedup) => {
                format!("{} of {} match, {speedup:.1}x", attempt["result"]["matching"], attempt["result"]["cases"])
            }
            None => format!("<pre>{}</pre>", escape(attempt["problem"].as_str().unwrap_or(""))),
        };
        let tokens = match (attempt["tokens"]["prompt"].as_u64(), attempt["tokens"]["completion"].as_u64()) {
            (Some(prompt), Some(completion)) => format!("{prompt} in, {completion} out"),
            _ => String::new(),
        };
        page.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:.0} s{}</td><td>{tokens}</td><td>{check}</td></tr>",
            attempt["attempt"],
            attempt["step"].as_str().unwrap_or(""),
            escape(attempt["model"].as_str().unwrap_or("")),
            attempt["agentSeconds"].as_f64().unwrap_or(0.0),
            if attempt["timedOut"].as_bool().unwrap_or(false) { " (timed out)" } else { "" },
        ));
    }
    page.push_str("</table>");
    if let Some((executed, lines)) = coverage_total(outcome) {
        page.push_str(&format!(
            "<h2>How much of the original the cases exercise</h2><p>The cases execute <b>{executed} of {lines}</b> lines of the original code ({:.0}%). Lines never executed are behaviour this check says nothing about.</p><table><tr><th>Unit</th><th>Lines executed</th><th>Lines never executed</th></tr>{}</table>",
            100.0 * executed as f64 / lines as f64,
            coverage_rows(outcome)
        ));
    }
    page.push_str("<p class=\"sub\">Parity is shown for the listed cases and the extra ones derived from them; inputs unlike those are not covered. Run <code>migrate verify</code> on the work folder to repeat the check.</p>");
    page
}

/// The same result as Markdown, ready to paste into a pull request.
pub fn markdown(result: &Value) -> String {
    let unit = result["unit"].as_str().unwrap_or("");
    let outcome = &result["result"];
    if !result["passed"].as_bool().unwrap_or(false) {
        return format!("## Rust port of `{unit}`\n\nNo port passed the parity check.\n");
    }
    let mut text = format!(
        "## Rust port of `{unit}`\n\n\
         | | Original | Rust |\n|---|---|---|\n\
         | Time for all cases (median) | {} | {} |\n\
         | Per call | {:.0} ns | {:.0} ns |\n\n\
         - **Parity:** {} of {} cases give the same result, including {} where both raise the same error type.\n\
         {}{}- **Speed:** {:.1}x faster. Only the calls are timed; both sides were run by `migrate`, not by the agent.\n\
         - **Agent:** {}{}, {} attempt(s).\n\
         - **Not covered:** inputs unlike those in `cases.jsonl`.\n\n\
         Ported together with its dependencies:\n\n",
        ms(&outcome["referenceMedianMs"]),
        ms(&outcome["portMedianMs"]),
        outcome["referenceNsPerCase"].as_f64().unwrap_or(0.0),
        outcome["portNsPerCase"].as_f64().unwrap_or(0.0),
        outcome["matching"],
        outcome["cases"],
        outcome["casesRaisingInReference"],
        held_out(outcome)
            .map(|(cases, matching)| format!(
                "- **Unseen inputs:** {matching} of {cases} extra cases match. `migrate` derives them from the listed cases by changing one value; the agent never sees them.\n"
            ))
            .unwrap_or_default(),
        coverage_total(outcome)
            .map(|(executed, lines)| {
                format!(
                    "- **Coverage:** the cases execute {executed} of {lines} lines of the original ({:.0}%).\n",
                    100.0 * executed as f64 / lines as f64
                )
            })
            .unwrap_or_default(),
        outcome["speedup"].as_f64().unwrap_or(0.0),
        result["agent"].as_str().unwrap_or(""),
        result["model"].as_str().map(|m| format!(" ({m})")).unwrap_or_default(),
        result["attempts"].as_array().map_or(0, Vec::len),
    );
    for id in result["closure"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        text.push_str(&format!("- `{id}`\n"));
    }
    text.push_str("\nTo repeat the check: `migrate verify <work folder>`.\n");
    text
}

fn held_out(outcome: &Value) -> Option<(u64, u64)> {
    Some((outcome["heldOut"]["cases"].as_u64()?, outcome["heldOut"]["matching"].as_u64()?))
}

/// One page for several ports: a row each, linking to its own report.
pub fn index(repo: &str, results: &[Value]) -> String {
    let passed = results.iter().filter(|r| r["passed"].as_bool().unwrap_or(false)).count();
    let mut page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Rust ports</title><style>{STYLE}</style>\
         <h1>Rust ports of <code>{}</code></h1><div class=\"sub\">{passed} of {} units ported with the same behaviour on every case</div>\
         <h2>Units</h2><table><tr><th>Unit</th><th>Result</th><th>Cases matching</th><th>Unseen cases</th><th>Original</th><th>Rust</th><th>Speedup</th></tr>",
        escape(repo),
        results.len()
    );
    for result in results {
        let outcome = &result["result"];
        let link = format!(
            "<a href=\"{}/report.html\"><code>{}</code></a>",
            escape(result["folder"].as_str().unwrap_or("")),
            escape(result["unit"].as_str().unwrap_or(""))
        );
        if result["passed"].as_bool().unwrap_or(false) {
            page.push_str(&format!(
                "<tr><td>{link}</td><td><span class=\"verdict pass\">passed</span></td><td>{} / {}</td><td>{}</td><td>{:.0} ns</td><td>{:.0} ns</td><td><b>{:.1}x</b></td></tr>",
                outcome["matching"],
                outcome["cases"],
                held_out(outcome).map(|(cases, matching)| format!("{matching} / {cases}")).unwrap_or_default(),
                outcome["referenceNsPerCase"].as_f64().unwrap_or(0.0),
                outcome["portNsPerCase"].as_f64().unwrap_or(0.0),
                outcome["speedup"].as_f64().unwrap_or(0.0),
            ));
        } else {
            page.push_str(&format!(
                "<tr><td>{link}</td><td><span class=\"verdict fail\">failed</span></td><td colspan=\"5\" class=\"sub\">no port passed in {} attempt(s)</td></tr>",
                result["attempts"].as_array().map_or(0, Vec::len)
            ));
        }
    }
    page.push_str("</table><p class=\"sub\">Times are per call, the median over repeated passes of each unit's cases. With more than one job at a time the timings disturb each other; run <code>migrate verify</code> on a folder for a clean measurement.</p>");
    page
}

/// Lines of the original executed by the cases, and lines holding code.
pub fn coverage_total(outcome: &Value) -> Option<(u64, u64)> {
    let units = outcome["coverage"].as_array()?;
    let sum = |key: &str| units.iter().filter_map(|u| u[key].as_u64()).sum::<u64>();
    Some((sum("executed"), sum("lines"))).filter(|(_, lines)| *lines > 0)
}

fn coverage_rows(outcome: &Value) -> String {
    let mut rows = String::new();
    for unit in outcome["coverage"].as_array().into_iter().flatten() {
        let missed: Vec<String> =
            unit["missed"].as_array().into_iter().flatten().take(30).map(Value::to_string).collect();
        rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{} of {}</td><td class=\"sub\">{}</td></tr>",
            escape(unit["id"].as_str().unwrap_or("")),
            unit["executed"],
            unit["lines"],
            if missed.is_empty() { "none".to_string() } else { missed.join(", ") }
        ));
    }
    rows
}
