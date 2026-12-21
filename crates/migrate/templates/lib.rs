use serde_json::Value;

/// One call of the ported code. `case` is one line of cases.jsonl.
/// Return Ok(result) or Err(name of the error type the original raises).
pub fn call(_case: &Value) -> Result<Value, String> {
    Err("NotImplemented".to_string())
}
