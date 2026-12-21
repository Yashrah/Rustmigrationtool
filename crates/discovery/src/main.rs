//! Usage:
//!   migrate-discovery <repo_dir> [--repo-url URL] [--commit SHA]
//!                     [--out FILE] [--details-out FILE]
//!                     [--language python|javascript|typescript]
//!
//! Without --language the checkout's most common source language is used.
//!
//! Prints the discovery document to stdout unless --out is given. Exit 0 on
//! success, 2 when repo_dir is not a directory or the arguments are wrong.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use migrate_discovery::{Language, analyze, report};

/// UTC time as `2026-01-02T03:04:05Z`.
fn timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rem / 3_600, rem % 3_600 / 60, rem % 60)
}

fn write(path: &str, value: &serde_json::Value) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    std::fs::write(path, text)
}

fn main() -> ExitCode {
    let mut repo: Option<String> = None;
    let mut options: [Option<String>; 5] = Default::default();
    let flags = ["--repo-url", "--commit", "--out", "--details-out", "--language"];
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(index) = flags.iter().position(|flag| *flag == arg) {
            options[index] = args.next();
        } else if repo.is_none() && !arg.starts_with("--") {
            repo = Some(arg);
        } else {
            eprintln!("error: unexpected argument: {arg}");
            return ExitCode::from(2);
        }
    }
    let [repo_url, commit, out, details_out, language] = options;
    let Some(repo) = repo else {
        eprintln!(
            "usage: migrate-discovery <repo_dir> [--repo-url URL] [--commit SHA] [--out FILE] [--details-out FILE] [--language NAME]"
        );
        return ExitCode::from(2);
    };
    let dir = match PathBuf::from(&repo).canonicalize() {
        Ok(dir) if dir.is_dir() => dir,
        _ => {
            eprintln!("error: not a directory: {repo}");
            return ExitCode::from(2);
        }
    };

    let language = match language.as_deref() {
        None | Some("auto") => Language::detect(&dir),
        Some(name) => match Language::parse(name) {
            Some(language) => language,
            None => {
                eprintln!("error: unsupported language: {name}");
                return ExitCode::from(2);
            }
        },
    };
    let analysis = analyze(&dir, language);
    let meta = report::Meta { repo_url, commit, generated_at: timestamp() };
    let (document, details) = report::assemble(analysis, &meta);
    let result = match &out {
        Some(path) => write(path, &document),
        None => {
            println!("{}", serde_json::to_string_pretty(&document).unwrap_or_default());
            Ok(())
        }
    }
    .and_then(|()| details_out.as_ref().map_or(Ok(()), |path| write(path, &details)));
    if let Err(error) = result {
        eprintln!("error: {error}");
        return ExitCode::from(1);
    }
    let summary = &document["summary"];
    eprintln!("discovery: {} files, {} routes, {} utils", summary["files"], summary["routes"], summary["utils"]);
    ExitCode::SUCCESS
}
