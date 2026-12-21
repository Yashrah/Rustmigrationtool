// Written by `migrate`. Exposes the port to Node. Cases and results cross as
// JSON text: building JavaScript objects key by key would drop a key named
// `__proto__`, which JSON.parse keeps.
use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde_json::Value;

fn parse(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| Error::new(Status::InvalidArg, e.to_string()))
}

/// The port's result for one case; an error carries the type name the
/// original throws as its message.
#[napi]
pub fn call(case: String) -> Result<String> {
    port::call(&parse(&case)?)
        .map(|value| value.to_string())
        .map_err(|kind| Error::new(Status::GenericFailure, kind))
}

/// The port's results for a list of cases in one crossing. A case that
/// throws gives {"err": type name} in its place.
#[napi]
pub fn call_many(cases: String) -> Result<String> {
    let Value::Array(cases) = parse(&cases)? else {
        return Err(Error::new(Status::InvalidArg, "expected a list of cases"));
    };
    let results: Vec<Value> = cases
        .iter()
        .map(|case| match port::call(case) {
            Ok(value) => serde_json::json!({ "ok": value }),
            Err(kind) => serde_json::json!({ "err": kind }),
        })
        .collect();
    Ok(Value::Array(results).to_string())
}
