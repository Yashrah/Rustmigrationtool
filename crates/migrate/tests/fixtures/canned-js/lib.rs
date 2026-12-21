use serde_json::{json, Value};

pub fn fnv1a(text: &str) -> u32 {
    let mut hash: u32 = 0x811c9dc5;
    for unit in text.encode_utf16() {
        hash ^= unit as u32;
        hash = hash.wrapping_mul(0x01000193);
    }
    hash
}

pub fn call(case: &Value) -> Result<Value, String> {
    match case.as_str() {
        Some(text) => Ok(json!(fnv1a(text))),
        None => Err("TypeError".to_string()),
    }
}
