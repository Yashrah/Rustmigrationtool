use serde_json::{json, Value};

pub fn call(case: &Value) -> Result<Value, String> {
    let angle = case.as_f64().ok_or("RangeError")?;
    let degrees = ((angle % 360.0) + 360.0) % 360.0;
    Ok(json!({"degrees": degrees, "turns": (angle / 360.0).floor()}))
}
