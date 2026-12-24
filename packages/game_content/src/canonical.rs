//! Canonical JSON: one exact byte string per value, so equal contents always have equal hashes.
//!
//! Object keys are sorted by their UTF-8 bytes, there is no whitespace, and numbers are whole numbers that JavaScript can
//! hold. Fractions are refused, because languages print them differently; decimals are stored as scaled integers.

use crate::MAX_INTEGER;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not a whole number between -{MAX_INTEGER} and {MAX_INTEGER}")]
    Number(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// The canonical JSON of anything serializable.
pub fn to_string<T: Serialize>(value: &T) -> Result<String, Error> {
    let mut out = String::new();
    write(&serde_json::to_value(value)?, &mut out)?;
    Ok(out)
}

/// The same content, indented with two spaces for files people read in Git. Ends with a newline.
pub fn to_pretty<T: Serialize>(value: &T) -> Result<String, Error> {
    // A canonical string parsed again keeps no order of its own, so the keys are sorted once more while writing.
    let mut out = String::new();
    write_pretty(&serde_json::to_value(value)?, 0, &mut out)?;
    out.push('\n');
    Ok(out)
}

/// The lowercase hex SHA-256 of some bytes.
pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn scalar(value: &Value, out: &mut String) -> Result<(), Error> {
    if let Value::Number(n) = value {
        let whole = n
            .as_i64()
            .filter(|i| (-MAX_INTEGER..=MAX_INTEGER).contains(i));
        let whole = whole.ok_or_else(|| Error::Number(n.to_string()))?;
        out.push_str(&whole.to_string());
    } else {
        out.push_str(&serde_json::to_string(value)?);
    }
    Ok(())
}

fn sorted(map: &serde_json::Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    entries
}

fn write(value: &Value, out: &mut String) -> Result<(), Error> {
    match value {
        Value::Object(map) => {
            out.push('{');
            for (i, (key, item)) in sorted(map).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key)?);
                out.push(':');
                write(item, out)?;
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out)?;
            }
            out.push(']');
        }
        other => scalar(other, out)?,
    }
    Ok(())
}

fn write_pretty(value: &Value, depth: usize, out: &mut String) -> Result<(), Error> {
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    match value {
        Value::Object(map) if !map.is_empty() => {
            out.push('{');
            for (i, (key, item)) in sorted(map).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                out.push_str(&serde_json::to_string(key)?);
                out.push_str(": ");
                write_pretty(item, depth + 1, out)?;
            }
            line(out, depth);
            out.push('}');
        }
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                write_pretty(item, depth + 1, out)?;
            }
            line(out, depth);
            out.push(']');
        }
        Value::Object(_) => out.push_str("{}"),
        Value::Array(_) => out.push_str("[]"),
        other => scalar(other, out)?,
    }
    Ok(())
}
