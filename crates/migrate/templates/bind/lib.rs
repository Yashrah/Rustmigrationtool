// Written by `migrate`. Exposes the port to Python. Cases and results are the
// JSON-style values of the parity check: None, bool, int, float, str, list,
// dict with str keys.
use pyo3::exceptions::{PyException, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use serde_json::Value;

pyo3::create_exception!(_native, PortError, PyException, "An error whose type is not a Python built-in; its name is args[0].");

fn to_value(object: &Bound<'_, PyAny>) -> PyResult<Value> {
    if object.is_none() {
        Ok(Value::Null)
    } else if let Ok(flag) = object.downcast::<PyBool>() {
        Ok(Value::Bool(flag.is_true()))
    } else if object.is_instance_of::<PyInt>() {
        match object.extract::<i64>() {
            Ok(number) => Ok(Value::from(number)),
            Err(_) => object
                .extract::<u64>()
                .map(Value::from)
                .map_err(|_| PyValueError::new_err("integers beyond 64 bits are not supported")),
        }
    } else if object.is_instance_of::<PyFloat>() {
        serde_json::Number::from_f64(object.extract::<f64>()?)
            .map(Value::Number)
            .ok_or_else(|| PyValueError::new_err("nan and infinity are not supported as inputs"))
    } else if object.is_instance_of::<PyString>() {
        Ok(Value::String(object.extract::<String>()?))
    } else if let Ok(list) = object.downcast::<PyList>() {
        list.iter().map(|item| to_value(&item)).collect::<PyResult<Vec<_>>>().map(Value::Array)
    } else if let Ok(tuple) = object.downcast::<PyTuple>() {
        tuple.iter().map(|item| to_value(&item)).collect::<PyResult<Vec<_>>>().map(Value::Array)
    } else if let Ok(dict) = object.downcast::<PyDict>() {
        let mut map = serde_json::Map::new();
        for (key, item) in dict.iter() {
            map.insert(key.extract::<String>()?, to_value(&item)?);
        }
        Ok(Value::Object(map))
    } else {
        Err(PyTypeError::new_err(format!("a case cannot contain a {}", object.get_type().name()?)))
    }
}

fn to_python(py: Python<'_>, value: &Value) -> PyResult<Py<PyAny>> {
    Ok(match value {
        Value::Null => py.None(),
        Value::Bool(flag) => PyBool::new(py, *flag).to_owned().into_any().unbind(),
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(int), _) => int.into_pyobject(py)?.into_any().unbind(),
            (_, Some(int)) => int.into_pyobject(py)?.into_any().unbind(),
            _ => number.as_f64().unwrap_or(f64::NAN).into_pyobject(py)?.into_any().unbind(),
        },
        Value::String(text) => PyString::new(py, text).into_any().unbind(),
        Value::Array(items) => {
            let items = items.iter().map(|item| to_python(py, item)).collect::<PyResult<Vec<_>>>()?;
            PyList::new(py, items)?.into_any().unbind()
        }
        Value::Object(map) => {
            // Tagged results: {"$float": "nan" | "inf" | "-inf"} and {"$bytes": hex}.
            if map.len() == 1 {
                if let Some(Value::String(kind)) = map.get("$float") {
                    let number = match kind.as_str() {
                        "inf" => f64::INFINITY,
                        "-inf" => f64::NEG_INFINITY,
                        _ => f64::NAN,
                    };
                    return Ok(number.into_pyobject(py)?.into_any().unbind());
                }
                if let Some(Value::String(hex)) = map.get("$bytes") {
                    let bytes: Vec<u8> = (0..hex.len() / 2)
                        .filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
                        .collect();
                    return Ok(PyBytes::new(py, &bytes).into_any().unbind());
                }
            }
            let dict = PyDict::new(py);
            for (key, item) in map {
                dict.set_item(key, to_python(py, item)?)?;
            }
            dict.into_any().unbind()
        }
    })
}

/// The error the original raises, by type name.
fn raise(py: Python<'_>, kind: &str) -> PyErr {
    let builtin = py.import("builtins").and_then(|module| module.getattr(kind));
    match builtin.and_then(|class| class.call0()) {
        Ok(error) if error.is_instance_of::<PyException>() => PyErr::from_value(error),
        _ => PortError::new_err(kind.to_string()),
    }
}

/// The port's result for one case.
#[pyfunction]
fn call(py: Python<'_>, case: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let case = to_value(case)?;
    match port::call(&case) {
        Ok(value) => to_python(py, &value),
        Err(kind) => Err(raise(py, &kind)),
    }
}

/// The port's results for a list of cases, computed without holding the
/// interpreter lock. A case that raises gives an exception object in its place.
#[pyfunction]
fn call_many(py: Python<'_>, cases: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let cases = cases.try_iter()?.map(|case| to_value(&case?)).collect::<PyResult<Vec<_>>>()?;
    let results: Vec<Result<Value, String>> = py.detach(|| cases.iter().map(port::call).collect());
    let mut out = Vec::with_capacity(results.len());
    for result in &results {
        out.push(match result {
            Ok(value) => to_python(py, value)?,
            Err(kind) => raise(py, kind).into_value(py).into_any(),
        });
    }
    Ok(PyList::new(py, out)?.into_any().unbind())
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("PortError", module.py().get_type::<PortError>())?;
    module.add_function(wrap_pyfunction!(call, module)?)?;
    module.add_function(wrap_pyfunction!(call_many, module)?)
}
