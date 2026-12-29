use super::scope::ParamScope;
use super::types::Value;
use crate::error::Warning;
use std::cell::RefCell;

/// Evaluate an expression string in the given scope.
/// Supports: + - * /, CSS Values L4 math functions, comparisons, and/or/not,
/// parentheses, `var(--name)`, `calc(...)`.
pub fn evaluate(expr: &str, scope: &ParamScope) -> Result<Value, Warning> {
    let resolving = RefCell::new(Vec::new());
    evaluate_with(expr, scope, &resolving)
}

fn evaluate_with(
    expr: &str,
    scope: &ParamScope,
    resolving: &RefCell<Vec<String>>,
) -> Result<Value, Warning> {
    let mut parser = Parser::new(expr.trim(), scope, resolving);
    let value = parser.parse_or()?;
    parser.skip_ws();
    if !parser.eof() {
        return Err(Warning::new(format!(
            "trailing input in expression: {}",
            expr
        )));
    }
    Ok(value)
}

/// Resolve an attribute value: literal, whole `var()`/`calc()`, or embedded expressions.
pub fn resolve_attr(raw: &str, scope: &ParamScope) -> Result<Value, Warning> {
    let s = raw.trim();
    if s.contains('[') {
        return Err(Warning::new(
            "bracket parameter refs are not supported; use var(--name)",
        ));
    }
    if s.contains("ref(") {
        return Err(Warning::new("ref(#id) is not supported"));
    }
    if !s.contains('(') {
        return Ok(Value::parse_literal(s));
    }
    // Whole-attribute expression — but `var(--L) 0 0` is an embedded vector list.
    if let Some(prefix) = whole_expr_prefix(s) {
        let chars: Vec<char> = s.chars().collect();
        if let Ok((_, next)) = take_paren_expr(&chars, 0, &prefix) {
            let rest: String = chars[next..].iter().collect();
            if !rest.trim().is_empty() {
                let expanded = expand_embedded(s, scope)?;
                return Ok(Value::parse_literal(&expanded));
            }
        }
        return evaluate(s, scope);
    }
    let expanded = expand_embedded(s, scope)?;
    Ok(Value::parse_literal(&expanded))
}

/// Historical alias for [`resolve_attr`].
///
/// Kept for API stability; prefer [`resolve_attr`]. Draft 0.2 rejects `ref(#id)`
/// inside the shared resolver, so the names no longer differ in behavior.
#[deprecated(note = "use resolve_attr; identical since draft 0.2 dropped ref(#id)")]
pub fn resolve_attr_no_ref(raw: &str, scope: &ParamScope) -> Result<Value, Warning> {
    resolve_attr(raw, scope)
}

/// If `s` starts with `var(`, `calc(`, or another math function, return the prefix including `(`.
fn whole_expr_prefix(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("var(") {
        return Some(s.chars().take(4).collect());
    }
    if let Some(name) = match_math_func_name(&lower) {
        // Preserve original casing for `take_paren_expr` on `s`.
        return Some(s.chars().take(name.len() + 1).collect());
    }
    None
}

/// Expand embedded `var(--*)` and math functions in annotation captions.
pub fn expand_caption(input: &str, scope: &ParamScope) -> Result<String, Warning> {
    if !input.contains('(') {
        return Ok(input.to_string());
    }
    expand_embedded(input, scope)
}

fn expand_embedded(input: &str, scope: &ParamScope) -> Result<String, Warning> {
    let mut out = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let rest = &input[byte_index(&chars, i)..];
        let rest_lower = rest.to_ascii_lowercase();
        if rest_lower.starts_with("ref(") {
            return Err(Warning::new("ref(#id) is not supported"));
        } else if at_ident_boundary(&chars, i) && rest_lower.starts_with("var(") {
            let prefix: String = rest.chars().take(4).collect();
            let (expr, next) = take_paren_expr(&chars, i, &prefix)?;
            let val = evaluate(&expr, scope)?;
            out.push_str(&val.expand_for_attr());
            i = next;
        } else if chars[i] == '[' {
            return Err(Warning::new(
                "bracket parameter refs are not supported; use var(--name)",
            ));
        } else if at_ident_boundary(&chars, i) {
            if let Some(name) = match_math_func_name(&rest_lower) {
                let prefix: String = rest.chars().take(name.len() + 1).collect();
                let (expr, next) = take_paren_expr(&chars, i, &prefix)?;
                let val = evaluate(&expr, scope)?;
                out.push_str(&val.expand_for_attr());
                i = next;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// True if a name at `i` is not a continuation of a dashed-ident (`foo-sin`, `--sin`).
/// Unary `-sin(` / `(-sin(` count as a boundary.
fn at_ident_boundary(chars: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let prev = chars[i - 1];
    if prev.is_ascii_alphanumeric() || prev == '_' {
        return false;
    }
    if prev == '-' {
        // `foo-sin` / `--sin` — hyphen joins the ident; leading `-sin` does not.
        if i >= 2 {
            let before = chars[i - 2];
            if before.is_ascii_alphanumeric() || before == '_' || before == '-' {
                return false;
            }
        }
        return true;
    }
    true
}

/// From `start` at the beginning of `prefix` (e.g. `calc(`), return the full
/// expression string including prefix/closing `)` and the next char index.
fn take_paren_expr(
    chars: &[char],
    start: usize,
    prefix: &str,
) -> Result<(String, usize), Warning> {
    let prefix_len = prefix.chars().count();
    let mut depth = 0i32;
    let mut i = start;
    while i < chars.len() {
        if i == start {
            i += prefix_len;
            depth = 1;
            continue;
        }
        match chars[i] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let expr: String = chars[start..=i].iter().collect();
                    return Ok((expr, i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err(Warning::new(format!("unclosed {prefix}")))
}

fn byte_index(chars: &[char], char_idx: usize) -> usize {
    chars[..char_idx].iter().map(|c| c.len_utf8()).sum()
}

/// CSS Values Level 4 math function names (lowercase).
/// Longer names first where one is a prefix of another (`atan2` / `atan`).
pub const MATH_FUNCS: &[&str] = &[
    "calc", "min", "max", "clamp", "round", "mod", "rem", "sin", "cos", "tan", "asin", "acos",
    "atan2", "atan", "pow", "sqrt", "hypot", "log", "exp", "abs", "sign",
];

fn match_math_func_name(lower_rest: &str) -> Option<&'static str> {
    for &name in MATH_FUNCS {
        if lower_rest.starts_with(name) {
            let after = &lower_rest[name.len()..];
            if after.starts_with('(') {
                return Some(name);
            }
        }
    }
    None
}

/// True if `lower` contains a call `name(` as a whole identifier (not a substring).
pub fn contains_math_or_var_call(lower: &str) -> bool {
    if contains_named_call(lower, "var") {
        return true;
    }
    for name in MATH_FUNCS {
        if contains_named_call(lower, name) {
            return true;
        }
    }
    false
}

fn name_boundary_at(bytes: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let prev = bytes[i - 1];
    if prev.is_ascii_alphanumeric() || prev == b'_' {
        return false;
    }
    if prev == b'-' {
        if i >= 2 {
            let before = bytes[i - 2];
            if before.is_ascii_alphanumeric() || before == b'_' || before == b'-' {
                return false;
            }
        }
        return true;
    }
    true
}

fn contains_named_call(lower: &str, name: &str) -> bool {
    let bytes = lower.as_bytes();
    let n = name.as_bytes();
    let mut i = 0;
    while i + n.len() < bytes.len() {
        if &bytes[i..i + n.len()] == n && bytes[i + n.len()] == b'(' {
            if name_boundary_at(bytes, i) {
                return true;
            }
        }
        i += 1;
    }
    false
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
    scope: &'a ParamScope,
    /// Bare custom-property names currently being re-evaluated (cycle guard).
    resolving: &'a RefCell<Vec<String>>,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str, scope: &'a ParamScope, resolving: &'a RefCell<Vec<String>>) -> Self {
        Self {
            input,
            pos: 0,
            scope,
            resolving,
        }
    }

    fn eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn peek(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.bump();
        }
    }

    fn starts_with(&self, s: &str) -> bool {
        self.input[self.pos..].starts_with(s)
    }

    fn starts_with_ci(&self, s: &str) -> bool {
        let rest = &self.input[self.pos..];
        rest.len() >= s.len() && rest[..s.len()].eq_ignore_ascii_case(s)
    }

    fn consume(&mut self, s: &str) -> bool {
        if self.starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn consume_ci(&mut self, s: &str) -> bool {
        if self.starts_with_ci(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn parse_or(&mut self) -> Result<Value, Warning> {
        let mut left = self.parse_and()?;
        loop {
            self.skip_ws();
            if self.consume("or") {
                // ensure word boundary
                if matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                    self.pos -= 2;
                    break;
                }
                let right = self.parse_and()?;
                let lb = left.as_bool().ok_or_else(|| {
                    Warning::new("type mismatch: expected bool in 'or'")
                })?;
                let rb = right.as_bool().ok_or_else(|| {
                    Warning::new("type mismatch: expected bool in 'or'")
                })?;
                left = Value::Bool(lb || rb);
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Value, Warning> {
        let mut left = self.parse_not()?;
        loop {
            self.skip_ws();
            if self.consume("and") {
                if matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                    self.pos -= 3;
                    break;
                }
                let right = self.parse_not()?;
                let lb = left.as_bool().ok_or_else(|| {
                    Warning::new("type mismatch: expected bool in 'and'")
                })?;
                let rb = right.as_bool().ok_or_else(|| {
                    Warning::new("type mismatch: expected bool in 'and'")
                })?;
                left = Value::Bool(lb && rb);
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Value, Warning> {
        self.skip_ws();
        if self.consume("not") {
            if matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                self.pos -= 3;
            } else {
                let v = self.parse_not()?;
                let b = v
                    .as_bool()
                    .ok_or_else(|| Warning::new("type mismatch: expected bool in 'not'"))?;
                return Ok(Value::Bool(!b));
            }
        }
        self.parse_cmp()
    }

    fn parse_cmp(&mut self) -> Result<Value, Warning> {
        let left = self.parse_add()?;
        self.skip_ws();
        let op = if self.consume("<=") {
            Some("<=")
        } else if self.consume(">=") {
            Some(">=")
        } else if self.consume("<>") {
            Some("<>")
        } else if self.consume("=") {
            Some("=")
        } else if self.consume("<") {
            Some("<")
        } else if self.consume(">") {
            Some(">")
        } else {
            None
        };
        if let Some(op) = op {
            let right = self.parse_add()?;
            let ln = left
                .as_number()
                .ok_or_else(|| Warning::new("type mismatch in comparison"))?;
            let rn = right
                .as_number()
                .ok_or_else(|| Warning::new("type mismatch in comparison"))?;
            // Spec §2.6: any comparison involving NaN is false; `=` / `<>` use 1e-9
            // (infinities compare by identity so `infinity = infinity` holds).
            let result = if ln.is_nan() || rn.is_nan() {
                false
            } else {
                match op {
                    "=" => {
                        if ln.is_infinite() || rn.is_infinite() {
                            ln == rn
                        } else {
                            (ln - rn).abs() < 1e-9
                        }
                    }
                    "<>" => {
                        if ln.is_infinite() || rn.is_infinite() {
                            ln != rn
                        } else {
                            (ln - rn).abs() >= 1e-9
                        }
                    }
                    "<" => ln < rn,
                    ">" => ln > rn,
                    "<=" => ln <= rn,
                    ">=" => ln >= rn,
                    _ => unreachable!(),
                }
            };
            Ok(Value::Bool(result))
        } else {
            Ok(left)
        }
    }

    fn parse_add(&mut self) -> Result<Value, Warning> {
        let mut left = self.parse_mul()?;
        loop {
            self.skip_ws();
            if self.consume("+") {
                let right = self.parse_mul()?;
                left = add_values(&left, &right)?;
            } else if self.consume("-") {
                let right = self.parse_mul()?;
                left = sub_values(&left, &right)?;
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Value, Warning> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            if self.consume("*") {
                let right = self.parse_unary()?;
                left = mul_values(&left, &right)?;
            } else if self.consume("/") {
                let right = self.parse_unary()?;
                left = div_values(&left, &right)?;
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Value, Warning> {
        self.skip_ws();
        if self.consume("-") {
            let v = self.parse_unary()?;
            return neg_value(&v);
        }
        if self.consume("+") {
            return self.parse_unary();
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Value, Warning> {
        self.skip_ws();
        // Math functions (including calc).
        let rest_lower = self.input[self.pos..].to_ascii_lowercase();
        if let Some(name) = match_math_func_name(&rest_lower) {
            self.pos += name.len();
            if !self.consume("(") {
                return Err(Warning::new(format!("expected '(' after {name}")));
            }
            return self.parse_math_call(name);
        }
        if self.consume("(") {
            let v = self.parse_or()?;
            self.skip_ws();
            if !self.consume(")") {
                return Err(Warning::new("expected ')'"));
            }
            return Ok(v);
        }
        if self.consume_ci("var(") {
            return self.parse_var_ref();
        }
        if self.consume("true") {
            return Ok(Value::Bool(true));
        }
        if self.consume("false") {
            return Ok(Value::Bool(false));
        }
        // calc-keywords
        if self.consume_keyword_ci("pi") {
            return Ok(Value::Number(std::f64::consts::PI));
        }
        if self.consume_keyword_ci("e") {
            return Ok(Value::Number(std::f64::consts::E));
        }
        if self.consume_keyword_ci("infinity") {
            return Ok(Value::Number(f64::INFINITY));
        }
        if self.consume_keyword_ci("-infinity") {
            return Ok(Value::Number(f64::NEG_INFINITY));
        }
        if self.consume_keyword_ci("nan") {
            return Ok(Value::Number(f64::NAN));
        }
        // number with optional angle unit
        let start = self.pos;
        if matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.') {
            while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-')
            {
                // careful with trailing +/-
                let c = self.peek().unwrap();
                if (c == '+' || c == '-') && self.pos > start {
                    let prev = self.input.as_bytes()[self.pos - 1];
                    if prev != b'e' && prev != b'E' {
                        break;
                    }
                }
                self.bump();
            }
            let num_str = &self.input[start..self.pos];
            let n: f64 = num_str
                .parse()
                .map_err(|_| Warning::new(format!("invalid number: {num_str}")))?;
            let deg = self.consume_angle_unit_to_degrees(n)?;
            return Ok(Value::Number(deg));
        }
        Err(Warning::new(format!(
            "unexpected token near: {}",
            &self.input[self.pos..]
        )))
    }

    fn consume_keyword_ci(&mut self, kw: &str) -> bool {
        if !self.starts_with_ci(kw) {
            return false;
        }
        let after = self.pos + kw.len();
        if after < self.input.len() {
            let c = self.input[after..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                return false;
            }
        }
        self.pos = after;
        true
    }

    /// If an angle unit follows the number, convert to degrees; otherwise return `n`.
    fn consume_angle_unit_to_degrees(&mut self, n: f64) -> Result<f64, Warning> {
        let rest = &self.input[self.pos..];
        let lower = rest.to_ascii_lowercase();
        let (unit_len, factor) = if lower.starts_with("deg") {
            (3, 1.0)
        } else if lower.starts_with("rad") {
            (3, 180.0 / std::f64::consts::PI)
        } else if lower.starts_with("grad") {
            (4, 0.9)
        } else if lower.starts_with("turn") {
            (4, 360.0)
        } else {
            return Ok(n);
        };
        // unit must be a complete identifier boundary
        let after = self.pos + unit_len;
        if after < self.input.len() {
            let c = self.input[after..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                return Ok(n);
            }
        }
        self.pos = after;
        Ok(n * factor)
    }

    fn parse_math_call(&mut self, name: &str) -> Result<Value, Warning> {
        match name {
            "calc" => {
                let v = self.parse_add()?;
                self.expect_close(name)?;
                Ok(v)
            }
            "min" => {
                let args = self.parse_comma_args(1, None)?;
                self.expect_close(name)?;
                fold_minmax(&args, true)
            }
            "max" => {
                let args = self.parse_comma_args(1, None)?;
                self.expect_close(name)?;
                fold_minmax(&args, false)
            }
            "clamp" => {
                let args = self.parse_comma_args(3, Some(3))?;
                self.expect_close(name)?;
                let min_v = as_num(&args[0], "clamp")?;
                let val = as_num(&args[1], "clamp")?;
                let max_v = as_num(&args[2], "clamp")?;
                // Rust f64::min/max ignore NaN; reject explicitly (§2.6 non-finite).
                if min_v.is_nan() || val.is_nan() || max_v.is_nan() {
                    return Err(Warning::new("clamp produced non-finite result"));
                }
                // CSS: max(MIN, min(VAL, MAX))
                finite_num(min_v.max(val.min(max_v)), "clamp")
            }
            "round" => self.parse_round_call(),
            "mod" => {
                let args = self.parse_comma_args(2, Some(2))?;
                self.expect_close(name)?;
                css_mod(as_num(&args[0], "mod")?, as_num(&args[1], "mod")?)
            }
            "rem" => {
                let args = self.parse_comma_args(2, Some(2))?;
                self.expect_close(name)?;
                css_rem(as_num(&args[0], "rem")?, as_num(&args[1], "rem")?)
            }
            "sin" | "cos" | "tan" => {
                let args = self.parse_comma_args(1, Some(1))?;
                self.expect_close(name)?;
                let deg = as_num(&args[0], name)?;
                let rad = deg.to_radians();
                let out = match name {
                    "sin" => rad.sin(),
                    "cos" => rad.cos(),
                    "tan" => rad.tan(),
                    _ => unreachable!(),
                };
                finite_num(out, name)
            }
            "asin" | "acos" | "atan" => {
                let args = self.parse_comma_args(1, Some(1))?;
                self.expect_close(name)?;
                let x = as_num(&args[0], name)?;
                let rad = match name {
                    "asin" => x.asin(),
                    "acos" => x.acos(),
                    "atan" => x.atan(),
                    _ => unreachable!(),
                };
                finite_num(rad.to_degrees(), name)
            }
            "atan2" => {
                // CSS atan2(y, x) — same order as JS Math.atan2
                let args = self.parse_comma_args(2, Some(2))?;
                self.expect_close(name)?;
                let y = as_num(&args[0], "atan2")?;
                let x = as_num(&args[1], "atan2")?;
                finite_num(y.atan2(x).to_degrees(), "atan2")
            }
            "pow" => {
                let args = self.parse_comma_args(2, Some(2))?;
                self.expect_close(name)?;
                finite_num(
                    as_num(&args[0], "pow")?.powf(as_num(&args[1], "pow")?),
                    "pow",
                )
            }
            "sqrt" => {
                let args = self.parse_comma_args(1, Some(1))?;
                self.expect_close(name)?;
                let x = as_num(&args[0], "sqrt")?;
                if x < 0.0 {
                    return Err(Warning::new("sqrt of negative number"));
                }
                finite_num(x.sqrt(), "sqrt")
            }
            "hypot" => {
                let args = self.parse_comma_args(1, None)?;
                self.expect_close(name)?;
                let mut sum = 0.0;
                for a in &args {
                    let n = as_num(a, "hypot")?;
                    sum += n * n;
                }
                finite_num(sum.sqrt(), "hypot")
            }
            "log" => {
                let args = self.parse_comma_args(1, Some(2))?;
                self.expect_close(name)?;
                let x = as_num(&args[0], "log")?;
                if x <= 0.0 {
                    return Err(Warning::new("log of non-positive number"));
                }
                let out = if args.len() == 1 {
                    x.ln()
                } else {
                    let base = as_num(&args[1], "log")?;
                    if base <= 0.0 || (base - 1.0).abs() < 1e-15 {
                        return Err(Warning::new("invalid log base"));
                    }
                    x.log(base)
                };
                finite_num(out, "log")
            }
            "exp" => {
                let args = self.parse_comma_args(1, Some(1))?;
                self.expect_close(name)?;
                finite_num(as_num(&args[0], "exp")?.exp(), "exp")
            }
            "abs" => {
                let args = self.parse_comma_args(1, Some(1))?;
                self.expect_close(name)?;
                finite_num(as_num(&args[0], "abs")?.abs(), "abs")
            }
            "sign" => {
                let args = self.parse_comma_args(1, Some(1))?;
                self.expect_close(name)?;
                let x = as_num(&args[0], "sign")?;
                if x.is_nan() {
                    return Err(Warning::new("sign produced non-finite result"));
                }
                let s = if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                };
                Ok(Value::Number(s))
            }
            _ => Err(Warning::new(format!("unknown math function: {name}"))),
        }
    }

    fn parse_round_call(&mut self) -> Result<Value, Warning> {
        self.skip_ws();
        // Optional rounding strategy: nearest | up | down | to-zero
        let strategy = if self.starts_with_ci("nearest")
            || self.starts_with_ci("up")
            || self.starts_with_ci("down")
            || self.starts_with_ci("to-zero")
        {
            let s = if self.consume_ci("nearest") {
                "nearest"
            } else if self.consume_ci("to-zero") {
                "to-zero"
            } else if self.consume_ci("up") {
                "up"
            } else if self.consume_ci("down") {
                "down"
            } else {
                "nearest"
            };
            self.skip_ws();
            if self.consume(",") {
                self.skip_ws();
            } else {
                return Err(Warning::new("round: expected ',' after strategy"));
            }
            s
        } else {
            "nearest"
        };
        let value = self.parse_add()?;
        self.skip_ws();
        let step = if self.consume(",") {
            self.skip_ws();
            self.parse_add()?
        } else {
            Value::Number(1.0)
        };
        self.expect_close("round")?;
        let v = as_num(&value, "round")?;
        let st = as_num(&step, "round")?;
        if st == 0.0 {
            return Err(Warning::new("round step must not be zero"));
        }
        let out = css_round(strategy, v, st);
        finite_num(out, "round")
    }

    fn parse_comma_args(
        &mut self,
        min: usize,
        max: Option<usize>,
    ) -> Result<Vec<Value>, Warning> {
        let mut args = Vec::new();
        self.skip_ws();
        if self.peek() == Some(')') {
            if min == 0 {
                return Ok(args);
            }
            return Err(Warning::new("math function requires arguments"));
        }
        loop {
            args.push(self.parse_add()?);
            self.skip_ws();
            if self.consume(",") {
                self.skip_ws();
                continue;
            }
            break;
        }
        if args.len() < min {
            return Err(Warning::new(format!(
                "expected at least {min} argument(s), got {}",
                args.len()
            )));
        }
        if let Some(max) = max {
            if args.len() > max {
                return Err(Warning::new(format!(
                    "expected at most {max} argument(s), got {}",
                    args.len()
                )));
            }
        }
        Ok(args)
    }

    fn expect_close(&mut self, name: &str) -> Result<(), Warning> {
        self.skip_ws();
        if !self.consume(")") {
            return Err(Warning::new(format!("unclosed {name}(")));
        }
        Ok(())
    }

    fn parse_var_ref(&mut self) -> Result<Value, Warning> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == ')' {
                break;
            }
            self.bump();
        }
        let inner = self.input[start..self.pos].trim();
        if !self.consume(")") {
            return Err(Warning::new("unclosed var("));
        }
        if !inner.starts_with("--") {
            return Err(Warning::new(
                "var() requires a dashed-ident like --name",
            ));
        }
        let name = &inner[2..];
        if name.is_empty() {
            return Err(Warning::new("empty var(--*) name"));
        }
        self.lookup_name(name)
    }

    fn lookup_name(&self, name: &str) -> Result<Value, Warning> {
        let v = self
            .scope
            .lookup(name)
            .ok_or_else(|| Warning::new(format!("undefined parameter: {name}")))?;
        // CSS-like: expression-valued custom properties are substituted then
        // re-evaluated (`--D: min(...)` / `10 + 20` / `pi` → `var(--D)`).
        // Opaque strings (`stainless`) are left as String.
        match v {
            Value::String(s) => {
                let t = s.trim();
                if t.is_empty() || !is_expr_like_custom_prop(t) {
                    return Ok(Value::String(s));
                }
                {
                    let mut stack = self.resolving.borrow_mut();
                    if stack.iter().any(|n| n == name) {
                        return Err(Warning::new(format!(
                            "cyclic custom property: {name}"
                        )));
                    }
                    stack.push(name.to_string());
                }
                let result = evaluate_with(t, self.scope, self.resolving);
                self.resolving.borrow_mut().pop();
                result
            }
            other => Ok(other),
        }
    }
}

/// Whether a stored custom-property string should be re-parsed on `var()`.
fn is_expr_like_custom_prop(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if contains_math_or_var_call(&lower) {
        return true;
    }
    match lower.as_str() {
        "pi" | "e" | "infinity" | "-infinity" | "nan" | "true" | "false" => {
            return true;
        }
        _ => {}
    }
    let t = s.trim();
    if t.starts_with('(') {
        return true;
    }
    if lower.ends_with("deg")
        || lower.ends_with("rad")
        || lower.ends_with("grad")
        || lower.ends_with("turn")
    {
        return true;
    }
    // Infix ops without a wrapping math call (`10 + 20`, `3*var` already
    // caught above). Dashed idents like `foo-bar` are not expressions.
    if t.contains(" + ")
        || t.contains(" - ")
        || t.contains(" * ")
        || t.contains(" / ")
        || t.contains('+')
        || t.contains('*')
        || t.contains('/')
    {
        return true;
    }
    false
}

fn as_num(v: &Value, ctx: &str) -> Result<f64, Warning> {
    v.as_number()
        .ok_or_else(|| Warning::new(format!("type mismatch in {ctx}: expected number")))
}

fn finite_num(n: f64, ctx: &str) -> Result<Value, Warning> {
    if !n.is_finite() {
        return Err(Warning::new(format!("{ctx} produced non-finite result")));
    }
    Ok(Value::Number(n))
}

fn fold_minmax(args: &[Value], is_min: bool) -> Result<Value, Warning> {
    let ctx = if is_min { "min" } else { "max" };
    let mut best = as_num(&args[0], ctx)?;
    // Rust f64::min/max ignore NaN; reject explicitly (§2.6 non-finite).
    if best.is_nan() {
        return Err(Warning::new(format!("{ctx} produced non-finite result")));
    }
    for a in &args[1..] {
        let n = as_num(a, ctx)?;
        if n.is_nan() {
            return Err(Warning::new(format!("{ctx} produced non-finite result")));
        }
        best = if is_min { best.min(n) } else { best.max(n) };
    }
    finite_num(best, ctx)
}

/// CSS mod(A, B): same sign as B; A - B * floor(A/B) with CSS floor toward -∞ semantics via trunc adjust.
fn css_mod(a: f64, b: f64) -> Result<Value, Warning> {
    if b == 0.0 {
        return Err(Warning::new("mod by zero"));
    }
    let r = a - b * (a / b).floor();
    finite_num(r, "mod")
}

/// CSS rem(A, B): truncating remainder, sign of A (JS `%`).
fn css_rem(a: f64, b: f64) -> Result<Value, Warning> {
    if b == 0.0 {
        return Err(Warning::new("rem by zero"));
    }
    finite_num(a % b, "rem")
}

fn css_round(strategy: &str, value: f64, step: f64) -> f64 {
    let q = value / step;
    let rounded = match strategy {
        "up" => q.ceil(),
        "down" => q.floor(),
        "to-zero" => q.trunc(),
        // nearest — ties away from zero per CSS (round half away from 0 via standard lib...
        // CSS "nearest" ties up (toward +∞). Use: floor(q + 0.5) style for positive;
        // for consistency with CSS Values: round(nearest) ties toward +∞.
        _ => {
            let f = q.floor();
            let c = q.ceil();
            if (q - f) < (c - q) {
                f
            } else if (c - q) < (q - f) {
                c
            } else {
                // tie → +∞
                c
            }
        }
    };
    rounded * step
}

fn finite_vec(vals: Vec<f64>, ctx: &str) -> Result<Value, Warning> {
    if vals.iter().any(|n| !n.is_finite()) {
        return Err(Warning::new(format!("{ctx} produced non-finite result")));
    }
    Ok(Value::Vector(vals))
}

fn add_values(a: &Value, b: &Value) -> Result<Value, Warning> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => finite_num(x + y, "addition"),
        (Value::Vector(x), Value::Vector(y)) if x.len() == y.len() => {
            finite_vec(x.iter().zip(y).map(|(a, b)| a + b).collect(), "addition")
        }
        (Value::Vector(x), Value::Number(y)) => {
            finite_vec(x.iter().map(|a| a + y).collect(), "addition")
        }
        (Value::Number(x), Value::Vector(y)) => {
            finite_vec(y.iter().map(|a| x + a).collect(), "addition")
        }
        _ => Err(Warning::new("type mismatch in addition")),
    }
}

fn sub_values(a: &Value, b: &Value) -> Result<Value, Warning> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => finite_num(x - y, "subtraction"),
        (Value::Vector(x), Value::Vector(y)) if x.len() == y.len() => {
            finite_vec(
                x.iter().zip(y).map(|(a, b)| a - b).collect(),
                "subtraction",
            )
        }
        (Value::Vector(x), Value::Number(y)) => {
            finite_vec(x.iter().map(|a| a - y).collect(), "subtraction")
        }
        _ => Err(Warning::new("type mismatch in subtraction")),
    }
}

fn mul_values(a: &Value, b: &Value) -> Result<Value, Warning> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => finite_num(x * y, "multiplication"),
        (Value::Vector(x), Value::Number(y)) | (Value::Number(y), Value::Vector(x)) => {
            finite_vec(x.iter().map(|a| a * y).collect(), "multiplication")
        }
        _ => Err(Warning::new("type mismatch in multiplication")),
    }
}

fn div_values(a: &Value, b: &Value) -> Result<Value, Warning> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if *y == 0.0 {
                return Err(Warning::new("division by zero"));
            }
            finite_num(x / y, "division")
        }
        (Value::Vector(x), Value::Number(y)) => {
            if *y == 0.0 {
                return Err(Warning::new("division by zero"));
            }
            finite_vec(x.iter().map(|a| a / y).collect(), "division")
        }
        _ => Err(Warning::new("type mismatch in division")),
    }
}

fn neg_value(v: &Value) -> Result<Value, Warning> {
    match v {
        Value::Number(n) => finite_num(-n, "unary minus"),
        Value::Vector(x) => finite_vec(x.iter().map(|a| -a).collect(), "unary minus"),
        _ => Err(Warning::new("type mismatch in unary minus")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::scope::ParamScope;

    #[test]
    fn arithmetic_and_compare() {
        let mut scope = ParamScope::new();
        scope.set_local("R", Value::Number(50.0));
        scope.set_local("D", Value::Number(200.0));
        assert_eq!(
            evaluate("var(--R) = 50", &scope).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            evaluate("calc(var(--D) - 10)", &scope).unwrap(),
            Value::Number(190.0)
        );
        assert_eq!(
            evaluate("calc(var(--R) / 3)", &scope).unwrap(),
            Value::Number(50.0 / 3.0)
        );
    }

    #[test]
    fn derived_custom_property_reevaluates_on_var() {
        // `.reality { --D: min(var(--P2), var(--P6) / 10); }` then
        // `width="calc(2 * var(--D))"`.
        let mut scope = ParamScope::new();
        scope.set_local("P2", Value::Number(135.0));
        scope.set_local("P6", Value::Number(200.0));
        scope.set_local(
            "D",
            Value::String("min(var(--P2), var(--P6) / 10)".into()),
        );
        scope.set_local(
            "H1",
            Value::String("calc(0.8 * var(--P4) - 0.9 * var(--P5) - var(--P2) / 2 - 5)".into()),
        );
        scope.set_local("P4", Value::Number(300.0));
        scope.set_local("P5", Value::Number(100.0));
        assert_eq!(
            evaluate("calc(2 * var(--D))", &scope).unwrap(),
            Value::Number(40.0)
        );
        assert_eq!(
            evaluate("var(--H1)", &scope).unwrap(),
            Value::Number(0.8 * 300.0 - 0.9 * 100.0 - 135.0 / 2.0 - 5.0)
        );
    }

    #[test]
    fn derived_infix_keyword_and_opaque_string() {
        let mut scope = ParamScope::new();
        scope.set_local("Sum", Value::String("10 + 20".into()));
        scope.set_local("HalfTurn", Value::String("pi".into()));
        scope.set_local("Label", Value::String("stainless".into()));
        assert_eq!(
            evaluate("calc(2 * var(--Sum))", &scope).unwrap(),
            Value::Number(60.0)
        );
        assert_eq!(
            evaluate("calc(var(--HalfTurn) / 2)", &scope).unwrap(),
            Value::Number(std::f64::consts::PI / 2.0)
        );
        // Opaque strings stay strings when `var()` is the whole attr.
        assert_eq!(
            evaluate("var(--Label)", &scope).unwrap(),
            Value::String("stainless".into())
        );
    }

    #[test]
    fn cyclic_custom_property_errors() {
        let mut scope = ParamScope::new();
        scope.set_local("A", Value::String("var(--B)".into()));
        scope.set_local("B", Value::String("var(--A)".into()));
        assert!(evaluate("var(--A)", &scope).is_err());
    }

    #[test]
    fn embedded_var_at_start_of_vector() {
        let mut scope = ParamScope::new();
        scope.set_local("len", Value::Number(200.0));
        assert_eq!(
            resolve_attr("var(--len) 0 0", &scope).unwrap(),
            Value::Vector(vec![200.0, 0.0, 0.0])
        );
        assert_eq!(
            resolve_attr("0 var(--len) 0", &scope).unwrap(),
            Value::Vector(vec![0.0, 200.0, 0.0])
        );
    }

    #[test]
    fn loop_value_and_components() {
        let mut scope = ParamScope::new();
        scope.set_local("loop-value", Value::Vector(vec![1.0, 2.0, 3.0]));
        scope.set_local("loop-value-x", Value::Number(1.0));
        assert_eq!(
            evaluate("var(--loop-value)", &scope).unwrap(),
            Value::Vector(vec![1.0, 2.0, 3.0])
        );
        assert_eq!(
            evaluate("calc(var(--loop-value-x) * 50)", &scope).unwrap(),
            Value::Number(50.0)
        );
    }

    #[test]
    fn reject_legacy_bracket_and_bare_var() {
        let scope = ParamScope::new();
        assert!(resolve_attr("[R]", &scope).is_err());
        assert!(evaluate("var(R)", &scope).is_err());
    }

    #[test]
    fn css_math_comparison_and_trig() {
        let mut scope = ParamScope::new();
        scope.set_local("A", Value::Number(90.0));
        scope.set_local("R", Value::Number(100.0));
        assert_eq!(
            evaluate("min(10, 20, 5)", &scope).unwrap(),
            Value::Number(5.0)
        );
        assert_eq!(
            evaluate("max(10, 20, 5)", &scope).unwrap(),
            Value::Number(20.0)
        );
        assert_eq!(
            evaluate("clamp(0, 50, 100)", &scope).unwrap(),
            Value::Number(50.0)
        );
        assert_eq!(
            evaluate("clamp(0, -10, 100)", &scope).unwrap(),
            Value::Number(0.0)
        );
        assert_eq!(
            evaluate("abs(-3)", &scope).unwrap(),
            Value::Number(3.0)
        );
        assert_eq!(
            evaluate("sign(-2)", &scope).unwrap(),
            Value::Number(-1.0)
        );
        let s = evaluate("sin(var(--A))", &scope).unwrap();
        assert!((s.as_number().unwrap() - 1.0).abs() < 1e-9);
        let c = evaluate("cos(0)", &scope).unwrap();
        assert!((c.as_number().unwrap() - 1.0).abs() < 1e-9);
        let scaled = evaluate("calc(sin(var(--A)) * var(--R))", &scope).unwrap();
        assert!((scaled.as_number().unwrap() - 100.0).abs() < 1e-9);
        let asin_v = evaluate("asin(0.5)", &scope).unwrap();
        assert!((asin_v.as_number().unwrap() - 30.0).abs() < 1e-9);
        let with_unit = evaluate("sin(90deg)", &scope).unwrap();
        assert!((with_unit.as_number().unwrap() - 1.0).abs() < 1e-9);
        let rad = evaluate("sin(1rad)", &scope).unwrap();
        assert!((rad.as_number().unwrap() - 1.0f64.sin()).abs() < 1e-9);
        let a2 = evaluate("atan2(0, 1)", &scope).unwrap();
        assert!((a2.as_number().unwrap() - 0.0).abs() < 1e-9);
        let a2b = evaluate("atan2(1, 0)", &scope).unwrap();
        assert!((a2b.as_number().unwrap() - 90.0).abs() < 1e-9);
    }

    #[test]
    fn embedded_math_ignores_substring_idents() {
        let scope = ParamScope::new();
        // `cosign` must not be parsed as embedded `sign(...)`.
        assert_eq!(
            resolve_attr("cosign(1) 0 0", &scope).unwrap(),
            Value::parse_literal("cosign(1) 0 0")
        );
        assert_eq!(
            resolve_attr("foo-sin(1) 0 0", &scope).unwrap(),
            Value::parse_literal("foo-sin(1) 0 0")
        );
    }

    #[test]
    fn unary_minus_before_math_call() {
        let scope = ParamScope::new();
        let v = resolve_attr("-sin(90)", &scope).unwrap();
        assert!((v.as_number().unwrap() + 1.0).abs() < 1e-9);
        assert_eq!(
            evaluate("calc(-sin(90))", &scope).unwrap(),
            Value::Number(-1.0)
        );
    }

    #[test]
    fn css_math_exp_and_round() {
        let scope = ParamScope::new();
        assert!((evaluate("sqrt(9)", &scope).unwrap().as_number().unwrap() - 3.0).abs() < 1e-9);
        assert!((evaluate("pow(2, 3)", &scope).unwrap().as_number().unwrap() - 8.0).abs() < 1e-9);
        assert!(
            (evaluate("hypot(3, 4)", &scope).unwrap().as_number().unwrap() - 5.0).abs() < 1e-9
        );
        assert_eq!(
            evaluate("round(2.5)", &scope).unwrap(),
            Value::Number(3.0) // tie toward +∞
        );
        assert_eq!(
            evaluate("round(down, 2.9)", &scope).unwrap(),
            Value::Number(2.0)
        );
        assert_eq!(
            evaluate("mod(7, 3)", &scope).unwrap(),
            Value::Number(1.0)
        );
        assert!((evaluate("pi", &scope).unwrap().as_number().unwrap() - std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn nested_and_standalone_math() {
        let scope = ParamScope::new();
        assert_eq!(
            evaluate("calc(min(1, 2) + max(3, 4))", &scope).unwrap(),
            Value::Number(5.0)
        );
        assert_eq!(
            resolve_attr("min(10, 20)", &scope).unwrap(),
            Value::Number(10.0)
        );
        assert_eq!(
            resolve_attr("sin(0) 0 0", &scope).unwrap(),
            Value::Vector(vec![0.0, 0.0, 0.0])
        );
    }

    #[test]
    fn equality_tolerance_and_nan() {
        let scope = ParamScope::new();
        assert_eq!(
            evaluate("calc(1 + 1e-10) = 1", &scope).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            evaluate("1 = 1.0000001", &scope).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            evaluate("NaN = NaN", &scope).unwrap(),
            Value::Bool(false)
        );
        // Spec: any comparison involving NaN is false (including `<>`).
        assert_eq!(
            evaluate("NaN <> NaN", &scope).unwrap(),
            Value::Bool(false)
        );
    }

    #[test]
    fn non_finite_and_domain_errors() {
        let scope = ParamScope::new();
        // tan(90°) may be a huge finite f64 due to π approximation; use clear domain / Inf cases.
        assert!(evaluate("asin(2)", &scope).is_err());
        assert!(evaluate("sqrt(-1)", &scope).is_err());
        assert!(evaluate("log(0)", &scope).is_err());
        assert!(evaluate("min(1, NaN)", &scope).is_err());
        assert!(evaluate("clamp(0, NaN, 1)", &scope).is_err());
        assert!(evaluate("calc(1e308 * 1e308)", &scope).is_err());
    }

    #[test]
    fn scientific_literal_and_angle_calc_attr() {
        let scope = ParamScope::new();
        assert_eq!(
            resolve_attr("1e-3", &scope).unwrap(),
            Value::Number(0.001)
        );
        assert_eq!(
            resolve_attr("calc(90deg)", &scope).unwrap(),
            Value::Number(90.0)
        );
        // Bare unit suffix is not a §2.4 numeric literal.
        assert!(matches!(
            resolve_attr("90deg", &scope).unwrap(),
            Value::String(_)
        ));
    }
}
