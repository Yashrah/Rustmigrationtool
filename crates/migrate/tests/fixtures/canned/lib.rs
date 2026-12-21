use serde_json::{json, Value};

fn clamp(value: i64, low: i64, high: i64) -> i64 {
    if value < low {
        low
    } else if value > high {
        high
    } else {
        value
    }
}

pub fn fit_within(width: i64, height: i64, max_width: i64, max_height: i64) -> Result<[i64; 2], String> {
    if width <= 0 || height <= 0 {
        return Err("ValueError".to_string());
    }
    let (w, h) = (width as f64, height as f64);
    let scale = (max_width as f64 / w).min(max_height as f64 / h).min(1.0);
    // Python's round() is round-half-to-even.
    let new_width = clamp((w * scale).round_ties_even() as i64, 1, max_width);
    let new_height = clamp((h * scale).round_ties_even() as i64, 1, max_height);
    Ok([new_width, new_height])
}

pub fn call(case: &Value) -> Result<Value, String> {
    let arg = |i: usize| case[i].as_i64().ok_or_else(|| "TypeError".to_string());
    let [w, h] = fit_within(arg(0)?, arg(1)?, arg(2)?, arg(3)?)?;
    Ok(json!([w, h]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn halves() {
        assert_eq!(super::fit_within(200, 100, 50, 50), Ok([50, 25]));
    }
}
