//! The expression language of widgets: `expr` fields and `{{…}}` in text. An expression that
//! cannot be read, or names a value the widget does not have, gives nothing rather than 0,
//! so a typo never shows as a real number.

use std::collections::{BTreeMap, BTreeSet};

use crate::types::StateVal;

/// What a `{{…}}` that cannot be read shows.
pub const UNREADABLE: &str = "—";

const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Val {
    Num(f64),
    Str(String),
}

impl Val {
    fn as_num(&self) -> f64 {
        match self {
            Self::Num(n) => {
                if n.is_finite() {
                    *n
                } else {
                    0.0
                }
            }
            Self::Str(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        }
    }

    fn as_bool(&self) -> bool {
        match self {
            Self::Num(n) => n.is_finite() && n.abs() > f64::EPSILON,
            Self::Str(s) => !s.is_empty(),
        }
    }

    fn as_display(&self) -> String {
        match self {
            Self::Num(n) => format_plain_number(*n),
            Self::Str(s) => s.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    LParen,
    RParen,
    Comma,
    Eq,
    Neq,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Bang,
}

fn tokenize(input: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num = chars[start..i]
                .iter()
                .collect::<String>()
                .parse::<f64>()
                .ok()?;
            out.push(Tok::Num(num));
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return None;
            }
            i += 1;
            out.push(Tok::Str(s));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
            continue;
        }

        let next = chars.get(i + 1).copied();
        match (ch, next) {
            ('=', Some('=')) => {
                out.push(Tok::Eq);
                i += 2;
            }
            ('!', Some('=')) => {
                out.push(Tok::Neq);
                i += 2;
            }
            ('<', Some('=')) => {
                out.push(Tok::Le);
                i += 2;
            }
            ('>', Some('=')) => {
                out.push(Tok::Ge);
                i += 2;
            }
            ('&', Some('&')) => {
                out.push(Tok::And);
                i += 2;
            }
            ('|', Some('|')) => {
                out.push(Tok::Or);
                i += 2;
            }
            ('+', _) => {
                out.push(Tok::Plus);
                i += 1;
            }
            ('-', _) => {
                out.push(Tok::Minus);
                i += 1;
            }
            ('*', _) => {
                out.push(Tok::Star);
                i += 1;
            }
            ('/', _) => {
                out.push(Tok::Slash);
                i += 1;
            }
            ('%', _) => {
                out.push(Tok::Percent);
                i += 1;
            }
            ('(', _) => {
                out.push(Tok::LParen);
                i += 1;
            }
            (')', _) => {
                out.push(Tok::RParen);
                i += 1;
            }
            (',', _) => {
                out.push(Tok::Comma);
                i += 1;
            }
            ('<', _) => {
                out.push(Tok::Lt);
                i += 1;
            }
            ('>', _) => {
                out.push(Tok::Gt);
                i += 1;
            }
            ('!', _) => {
                out.push(Tok::Bang);
                i += 1;
            }
            _ => return None,
        }
    }

    Some(out)
}

struct Parser<'a> {
    tokens: &'a [Tok],
    pos: usize,
    state: &'a BTreeMap<String, StateVal>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&Tok> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn parse_or(&mut self, depth: usize) -> Option<Val> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut lhs = self.parse_and(depth + 1)?;
        while matches!(self.peek(), Some(Tok::Or)) {
            self.next();
            let rhs = self.parse_and(depth + 1)?;
            lhs = Val::Num(if lhs.as_bool() || rhs.as_bool() {
                1.0
            } else {
                0.0
            });
        }
        Some(lhs)
    }

    fn parse_and(&mut self, depth: usize) -> Option<Val> {
        let mut lhs = self.parse_cmp(depth + 1)?;
        while matches!(self.peek(), Some(Tok::And)) {
            self.next();
            let rhs = self.parse_cmp(depth + 1)?;
            lhs = Val::Num(if lhs.as_bool() && rhs.as_bool() {
                1.0
            } else {
                0.0
            });
        }
        Some(lhs)
    }

    fn parse_cmp(&mut self, depth: usize) -> Option<Val> {
        let mut lhs = self.parse_add(depth + 1)?;
        while let Some(op @ (Tok::Eq | Tok::Neq | Tok::Lt | Tok::Le | Tok::Gt | Tok::Ge)) =
            self.peek().cloned()
        {
            self.next();
            let rhs = self.parse_add(depth + 1)?;
            let matched = match (&lhs, &rhs, &op) {
                (Val::Str(a), Val::Str(b), Tok::Eq) => a == b,
                (Val::Str(a), Val::Str(b), Tok::Neq) => a != b,
                _ => {
                    let a = lhs.as_num();
                    let b = rhs.as_num();
                    match op {
                        Tok::Eq => (a - b).abs() < 1e-9,
                        Tok::Neq => (a - b).abs() >= 1e-9,
                        Tok::Lt => a < b,
                        Tok::Le => a <= b,
                        Tok::Gt => a > b,
                        Tok::Ge => a >= b,
                        _ => false,
                    }
                }
            };
            lhs = Val::Num(if matched { 1.0 } else { 0.0 });
        }
        Some(lhs)
    }

    fn parse_add(&mut self, depth: usize) -> Option<Val> {
        let mut lhs = self.parse_mul(depth + 1)?;
        while let Some(op @ (Tok::Plus | Tok::Minus)) = self.peek().cloned() {
            self.next();
            let rhs = self.parse_mul(depth + 1)?;
            let a = lhs.as_num();
            let b = rhs.as_num();
            lhs = Val::Num(match op {
                Tok::Plus => a + b,
                Tok::Minus => a - b,
                _ => unreachable!(),
            });
        }
        Some(lhs)
    }

    fn parse_mul(&mut self, depth: usize) -> Option<Val> {
        let mut lhs = self.parse_unary(depth + 1)?;
        while let Some(op @ (Tok::Star | Tok::Slash | Tok::Percent)) = self.peek().cloned() {
            self.next();
            let rhs = self.parse_unary(depth + 1)?;
            let a = lhs.as_num();
            let b = rhs.as_num();
            lhs = Val::Num(match op {
                Tok::Star => a * b,
                Tok::Slash => {
                    if b.abs() < f64::EPSILON {
                        0.0
                    } else {
                        a / b
                    }
                }
                Tok::Percent => {
                    if b.abs() < f64::EPSILON {
                        0.0
                    } else {
                        a % b
                    }
                }
                _ => unreachable!(),
            });
        }
        Some(lhs)
    }

    fn parse_unary(&mut self, depth: usize) -> Option<Val> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek().cloned() {
            Some(Tok::Minus) => {
                self.next();
                Some(Val::Num(-self.parse_unary(depth + 1)?.as_num()))
            }
            Some(Tok::Plus) => {
                self.next();
                self.parse_unary(depth + 1)
            }
            Some(Tok::Bang) => {
                self.next();
                let v = self.parse_unary(depth + 1)?;
                Some(Val::Num(if v.as_bool() { 0.0 } else { 1.0 }))
            }
            _ => self.parse_primary(depth + 1),
        }
    }

    fn parse_primary(&mut self, depth: usize) -> Option<Val> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.next()?.clone() {
            Tok::Num(n) => Some(Val::Num(n)),
            Tok::Str(s) => Some(Val::Str(s)),
            Tok::LParen => {
                let inner = self.parse_or(depth + 1)?;
                if !matches!(self.next(), Some(Tok::RParen)) {
                    return None;
                }
                Some(inner)
            }
            Tok::Ident(name) => {
                if matches!(self.peek(), Some(Tok::LParen)) {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Tok::RParen)) {
                        loop {
                            args.push(self.parse_or(depth + 1)?);
                            if matches!(self.peek(), Some(Tok::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Tok::RParen)) {
                        return None;
                    }
                    return eval_fn(&name, &args);
                }
                if name == "true" {
                    return Some(Val::Num(1.0));
                }
                if name == "false" {
                    return Some(Val::Num(0.0));
                }
                match self.state.get(&name) {
                    Some(StateVal::Bool(b)) => Some(Val::Num(if *b { 1.0 } else { 0.0 })),
                    Some(StateVal::Number(n)) => Some(Val::Num(*n)),
                    Some(StateVal::String(s)) => Some(Val::Str(s.clone())),
                    None => None,
                }
            }
            _ => None,
        }
    }
}

fn eval_fn(name: &str, args: &[Val]) -> Option<Val> {
    match name {
        "min" => {
            if args.is_empty() {
                return Some(Val::Num(0.0));
            }
            let v = args.iter().map(Val::as_num).fold(f64::INFINITY, f64::min);
            Some(Val::Num(v))
        }
        "max" => {
            if args.is_empty() {
                return Some(Val::Num(0.0));
            }
            let v = args
                .iter()
                .map(Val::as_num)
                .fold(f64::NEG_INFINITY, f64::max);
            Some(Val::Num(v))
        }
        "round" => Some(Val::Num(args.first().map_or(0.0, Val::as_num).round())),
        "floor" => Some(Val::Num(args.first().map_or(0.0, Val::as_num).floor())),
        "ceil" => Some(Val::Num(args.first().map_or(0.0, Val::as_num).ceil())),
        "abs" => Some(Val::Num(args.first().map_or(0.0, Val::as_num).abs())),
        "pow" => {
            let a = args.first().map_or(0.0, Val::as_num);
            let b = args.get(1).map_or(1.0, Val::as_num);
            let p = a.powf(b);
            Some(Val::Num(if p.is_finite() { p } else { 0.0 }))
        }
        "clamp" => {
            let v = args.first().map_or(0.0, Val::as_num);
            let lo = args.get(1).map_or(0.0, Val::as_num);
            let hi = args.get(2).map_or(100.0, Val::as_num);
            Some(Val::Num(v.clamp(lo.min(hi), lo.max(hi))))
        }
        "if" => {
            let cond = args.first().is_some_and(Val::as_bool);
            if cond {
                args.get(1).cloned().or(Some(Val::Num(0.0)))
            } else {
                args.get(2).cloned().or(Some(Val::Num(0.0)))
            }
        }
        "currency" => Some(Val::Str(format_value(
            args.first().map_or(0.0, Val::as_num),
            Some("currency"),
            Some("$"),
            None,
        ))),
        "compact" => Some(Val::Str(format_value(
            args.first().map_or(0.0, Val::as_num),
            Some("compact"),
            None,
            None,
        ))),
        "percent" => Some(Val::Str(format_value(
            args.first().map_or(0.0, Val::as_num),
            Some("percent"),
            None,
            None,
        ))),
        "number" => Some(Val::Str(format_value(
            args.first().map_or(0.0, Val::as_num),
            Some("number"),
            None,
            None,
        ))),
        _ => None,
    }
}

fn eval_val(expr: &str, state: &BTreeMap<String, StateVal>) -> Option<Val> {
    let tokens = tokenize(expr)?;
    if tokens.is_empty() {
        return None;
    }
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        state,
    };
    let val = parser.parse_or(0)?;
    if parser.pos != parser.tokens.len() {
        return None;
    }
    Some(val)
}

pub fn eval_number(expr: &str, state: &BTreeMap<String, StateVal>) -> Option<f64> {
    eval_val(expr, state).map(|v| v.as_num())
}

pub fn eval_template(template: &str, state: &BTreeMap<String, StateVal>) -> String {
    if !template.contains("{{") {
        return template.to_owned();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        if let Some(end) = after_open.find("}}") {
            let expr = after_open[..end].trim();
            if let Some(val) = eval_val(expr, state) {
                out.push_str(&val.as_display());
            } else {
                out.push_str(UNREADABLE);
            }
            rest = &after_open[end + 2..];
        } else {
            out.push_str("{{");
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

/// The expressions inside a template's closed `{{…}}`.
pub fn template_exprs(template: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            break;
        };
        out.push(after_open[..end].trim());
        rest = &after_open[end + 2..];
    }
    out
}

/// Why `expr` would give nothing in a widget whose values are named `known`, if it would.
pub fn check_expr(expr: &str, known: &BTreeSet<String>) -> Result<(), String> {
    let Some(tokens) = tokenize(expr) else {
        return Err(format!("expression `{expr}` cannot be read"));
    };
    let mut unknown: Vec<&str> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if let Tok::Ident(name) = token {
            let is_call = matches!(tokens.get(index + 1), Some(Tok::LParen));
            if !is_call
                && name != "true"
                && name != "false"
                && !known.contains(name)
                && !unknown.contains(&name.as_str())
            {
                unknown.push(name);
            }
        }
    }
    if !unknown.is_empty() {
        let names = unknown
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "expression `{expr}` uses {names}, which is not in `state` or a control's `state_key`"
        ));
    }
    let sample: BTreeMap<String, StateVal> = known
        .iter()
        .map(|name| (name.clone(), StateVal::Number(1.0)))
        .collect();
    match eval_val(expr, &sample) {
        Some(_) => Ok(()),
        None => Err(format!("expression `{expr}` cannot be read")),
    }
}

fn format_with_commas(n: f64, decimals: usize) -> String {
    let n = if n.is_finite() { n } else { 0.0 };
    let sign = if n < 0.0 { "-" } else { "" };
    let abs = n.abs();
    let fixed = format!("{abs:.decimals$}");
    let (int_part, frac_part) = fixed.split_once('.').unwrap_or((fixed.as_str(), ""));
    let mut rev_grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev_grouped.push(',');
        }
        rev_grouped.push(ch);
    }
    let grouped: String = rev_grouped.chars().rev().collect();
    if frac_part.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac_part}")
    }
}

pub fn format_plain_number(n: f64) -> String {
    let n = if n.is_finite() { n } else { 0.0 };
    if (n - n.round()).abs() < 1e-6 {
        format_with_commas(n.round(), 0)
    } else {
        let raw = format_with_commas(n, 2);
        raw.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

pub fn format_compact(n: f64) -> String {
    let n = if n.is_finite() { n } else { 0.0 };
    let abs = n.abs();
    let trim_one = |scaled: f64, suffix: &str| {
        let s = format!("{scaled:.1}");
        let trimmed = s.strip_suffix(".0").unwrap_or(&s);
        format!("{trimmed}{suffix}")
    };
    if abs >= 1e9 {
        trim_one(n / 1e9, "B")
    } else if abs >= 1e6 {
        trim_one(n / 1e6, "M")
    } else if abs >= 1e3 {
        trim_one(n / 1e3, "K")
    } else {
        format_plain_number(n)
    }
}

pub fn format_value(
    value: f64,
    format: Option<&str>,
    prefix: Option<&str>,
    unit: Option<&str>,
) -> String {
    let kind = format.map(|s| s.trim().to_ascii_lowercase());
    let default_prefix = match kind.as_deref() {
        Some("currency") if prefix.is_none() => "$",
        _ => prefix.unwrap_or(""),
    };
    let core = match kind.as_deref() {
        Some("compact") => format_compact(value),
        Some("percent") => format!("{}%", format_plain_number(value)),
        Some("currency") => {
            if (value - value.round()).abs() < 1e-4 {
                format_with_commas(value.round(), 0)
            } else {
                format_with_commas(value, 2)
            }
        }
        _ => format_plain_number(value),
    };
    let suffix = unit.unwrap_or("");
    format!("{default_prefix}{core}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_functions_and_conditionals() {
        let mut state = BTreeMap::new();
        state.insert("seats".into(), StateVal::Number(10.0));
        state.insert("price".into(), StateVal::Number(25.0));
        state.insert("annual".into(), StateVal::Bool(true));
        state.insert("plan".into(), StateVal::String("Pro".into()));

        assert_eq!(
            eval_number("seats * price * if(annual, 0.8, 1)", &state),
            Some(200.0)
        );
        assert_eq!(
            eval_number("if(plan == \"Pro\", 50, 20)", &state),
            Some(50.0)
        );
        assert_eq!(
            eval_number("clamp(seats * 20, 0, 150)", &state),
            Some(150.0)
        );
        assert_eq!(eval_number("round(10 / 3)", &state), Some(3.0));
        assert_eq!(eval_number("10 / 0", &state), Some(0.0));
    }

    #[test]
    fn interpolates_templates_and_formats_values() {
        let mut state = BTreeMap::new();
        state.insert("seats".into(), StateVal::Number(12.0));
        state.insert("mrr".into(), StateVal::Number(14500.0));
        assert_eq!(
            eval_template(
                "Quote {{seats}} seats: {{currency(mrr)}} ({{compact(mrr)}})",
                &state
            ),
            "Quote 12 seats: $14,500 (14.5K)"
        );
        assert_eq!(format_value(24.5, Some("percent"), None, None), "24.5%");
    }

    #[test]
    fn rejects_malformed_expressions_without_panicking() {
        let state = BTreeMap::new();
        assert_eq!(eval_number("1 + * 2", &state), None);
        assert_eq!(eval_number("(1 + 2", &state), None);
        assert_eq!(eval_template("Bad {{1 + }} ok", &state), "Bad — ok");
    }

    #[test]
    fn a_name_the_widget_does_not_have_gives_nothing_and_is_named_by_the_check() {
        let mut state = BTreeMap::new();
        state.insert("seats".into(), StateVal::Number(4.0));
        assert_eq!(eval_number("seats * prce", &state), None);
        assert_eq!(eval_template("{{seats * prce}} total", &state), "— total");

        let known: BTreeSet<String> = ["seats".to_owned()].into();
        assert!(check_expr("round(seats * 2) + if(true, 1, 0)", &known).is_ok());
        let err = check_expr("seats * prce + prce", &known).unwrap_err();
        assert!(err.contains("uses `prce`, which is not in"), "{err}");
        assert!(check_expr("seats * ", &known).is_err());
        assert!(check_expr("nosuchfn(seats)", &known).is_err());
        assert_eq!(
            template_exprs("{{a}} and {{ b + 1 }} but {{open"),
            ["a", "b + 1"]
        );
    }
}
