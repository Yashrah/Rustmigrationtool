// Written by `migrate`; do not edit. Times port::call over the cases.
use std::hint::black_box;
use std::io::Write;
use std::time::Instant;

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cases: Vec<Value> = std::fs::read_to_string(&args[1])
        .expect("cases file")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("case is JSON"))
        .collect();
    let repeat: usize = args[3].parse().expect("repeat");
    let mut times = Vec::new();
    let mut out = Vec::new();
    for _ in 0..repeat {
        out.clear();
        let start = Instant::now();
        for case in &cases {
            out.push(black_box(port::call(black_box(case))));
        }
        times.push(start.elapsed().as_nanos() as u64);
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(&args[2]).expect("output file"));
    for result in out {
        let line = match result {
            Ok(value) => json!({"ok": value}),
            Err(kind) => json!({"err": kind}),
        };
        writeln!(file, "{line}").expect("write");
    }
    println!("{}", json!({"loop_ns": times}));
}
