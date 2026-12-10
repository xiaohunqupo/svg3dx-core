use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Runtime value in the svg3dx parameter / expression system.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Vector(Vec<f64>),
    Bool(bool),
    String(String),
    /// Nested object (e.g. `<s3dx:section>` after evaluation).
    Map(IndexMap<String, Value>),
    /// Nested list (e.g. multiple loft sections).
    List(Vec<Value>),
}

impl Value {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Bool(true) => Some(1.0),
            Value::Bool(false) => Some(0.0),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => Some(*n != 0.0),
            _ => None,
        }
    }

    pub fn as_vector(&self) -> Option<&[f64]> {
        match self {
            Value::Vector(v) => Some(v),
            _ => None,
        }
    }

    pub fn component(&self, axis: &str) -> Option<f64> {
        let v = self.as_vector()?;
        let idx = match axis {
            "x" | "X" => 0,
            "y" | "Y" => 1,
            "z" | "Z" => 2,
            _ => return None,
        };
        v.get(idx).copied()
    }

    /// Expand for attribute embedding: vectors become space-separated numbers.
    pub fn expand_for_attr(&self) -> String {
        match self {
            Value::Number(n) => format_number(*n),
            Value::Vector(v) => v
                .iter()
                .map(|n| format_number(*n))
                .collect::<Vec<_>>()
                .join(" "),
            Value::Bool(b) => b.to_string(),
            Value::String(s) => s.clone(),
            Value::Map(_) | Value::List(_) => String::new(),
        }
    }

    /// Parse a CSS custom-property / attribute literal per spec §2.4.
    pub fn parse_literal(raw: &str) -> Self {
        let s = raw.trim();
        if s.is_empty() {
            return Value::String(String::new());
        }
        if s.eq_ignore_ascii_case("true") {
            return Value::Bool(true);
        }
        if s.eq_ignore_ascii_case("false") {
            return Value::Bool(false);
        }
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() == 1 {
            if let Ok(n) = parts[0].parse::<f64>() {
                return Value::Number(n);
            }
            return Value::String(s.to_string());
        }
        let mut nums = Vec::with_capacity(parts.len());
        for p in &parts {
            match p.parse::<f64>() {
                Ok(n) => nums.push(n),
                Err(_) => return Value::String(s.to_string()),
            }
        }
        Value::Vector(nums)
    }

    /// Convert a JSON value used by FFI hosts into a runtime [`Value`].
    ///
    /// JSON `null` becomes an empty string (not the literal `"null"`).
    pub fn from_json(v: serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => Value::String(String::new()),
            serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::Bool(b) => Value::Bool(b),
            serde_json::Value::String(s) => Value::parse_literal(&s),
            serde_json::Value::Array(arr) => {
                let nums: Option<Vec<f64>> = arr.iter().map(|x| x.as_f64()).collect();
                match nums {
                    Some(v) => Value::Vector(v),
                    None => Value::String(serde_json::Value::Array(arr).to_string()),
                }
            }
            other => Value::parse_literal(&other.to_string()),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.expand_for_attr())
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{}", n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_literals() {
        assert_eq!(Value::parse_literal("42"), Value::Number(42.0));
        assert_eq!(
            Value::parse_literal("1 0 0"),
            Value::Vector(vec![1.0, 0.0, 0.0])
        );
        assert_eq!(Value::parse_literal("true"), Value::Bool(true));
        assert_eq!(
            Value::parse_literal("solid"),
            Value::String("solid".into())
        );
    }

    #[test]
    fn from_json_null_is_empty_string() {
        assert_eq!(
            Value::from_json(serde_json::Value::Null),
            Value::String(String::new())
        );
        assert_eq!(
            Value::from_json(serde_json::json!(12)),
            Value::Number(12.0)
        );
    }
}
