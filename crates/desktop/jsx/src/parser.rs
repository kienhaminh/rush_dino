//! Single-pass streaming-aware parser for JSX + lightweight JS expressions.
//!
//! Handles top-level statements (`const`, `let`, `function`, `return`), arrow functions,
//! template literals, array/object literals, and JSX trees with automatic tag closing when
//! `streaming` is enabled.

use crate::ast::{
    BinOp, Expr, JsxAttr, JsxChild, JsxElement, ProgramAst, Stmt, TemplatePart, UnOp,
};
use crate::constants::MAX_DEPTH;

pub(crate) fn parse_program(source: &str, streaming: bool) -> (ProgramAst, Vec<String>) {
    let mut parser = Parser::new(source, streaming);
    let mut stmts = Vec::new();
    let mut root = None;

    parser.skip_ws();
    while !parser.eof() {
        let start_pos = parser.pos;
        match parser.parse_stmt() {
            Ok(Stmt::Expr(expr)) => {
                if matches!(expr, Expr::Jsx(_) | Expr::Fragment(_)) {
                    root = Some(expr);
                } else {
                    stmts.push(Stmt::Expr(expr));
                }
            }
            Ok(Stmt::Return(expr)) => {
                root = Some(expr);
            }
            Ok(stmt) => stmts.push(stmt),
            Err(err) => {
                if streaming {
                    // During streaming, stop cleanly at an incomplete trailing statement.
                    break;
                }
                parser.issues.push(err);
                if parser.pos == start_pos {
                    parser.skip_to_next_line();
                }
            }
        }
        parser.eat_char(';');
        parser.skip_ws();
    }

    // If the LLM wrapped everything in a single function component (`function App() { ... }`)
    // with no bare root JSX, call it automatically.
    if root.is_none()
        && let Some(Stmt::FnDecl { name, params, .. }) = stmts.last()
        && params.is_empty()
    {
        root = Some(Expr::Call {
            callee: Box::new(Expr::Ident(name.clone())),
            args: Vec::new(),
        });
    }

    (ProgramAst { stmts, root }, parser.issues)
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    streaming: bool,
    depth: usize,
    issues: Vec<String>,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, streaming: bool) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            streaming,
            depth: 0,
            issues: Vec::new(),
        }
    }

    fn eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        self.src[self.pos..].starts_with(s)
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn eat_char(&mut self, ch: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(ch as u8) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_str(&mut self, s: &str) -> bool {
        self.skip_ws();
        if self.starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        self.skip_ws();
        if !self.starts_with(kw) {
            return false;
        }
        let next = self.peek_at(kw.len());
        if next.is_some_and(is_ident_continue) {
            return false;
        }
        self.pos += kw.len();
        true
    }

    fn skip_ws(&mut self) {
        while !self.eof() {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => {
                    self.pos += 1;
                }
                Some(b'/') if self.peek_at(1) == Some(b'/') => {
                    self.pos += 2;
                    while !self.eof() && self.peek() != Some(b'\n') {
                        self.pos += 1;
                    }
                }
                Some(b'/') if self.peek_at(1) == Some(b'*') => {
                    self.pos += 2;
                    while !self.eof() && !self.starts_with("*/") {
                        self.pos += 1;
                    }
                    if self.starts_with("*/") {
                        self.pos += 2;
                    }
                }
                _ => break,
            }
        }
    }

    fn skip_to_next_line(&mut self) {
        while !self.eof() && self.peek() != Some(b'\n') {
            self.pos += 1;
        }
        if self.peek() == Some(b'\n') {
            self.pos += 1;
        }
    }

    fn parse_ident(&mut self) -> Result<String, String> {
        self.skip_ws();
        let start = self.pos;
        let Some(first) = self.peek() else {
            return Err("unexpected end of input while expecting identifier".to_owned());
        };
        if !is_ident_start(first) {
            return Err(format!("expected identifier near '{}'", self.snippet()));
        }
        self.pos += 1;
        while let Some(b) = self.peek() {
            if is_ident_continue(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(self.src[start..self.pos].to_owned())
    }

    fn snippet(&self) -> &str {
        let end = self.src.len().min(self.pos + 24);
        let mut safe_end = end;
        while safe_end > self.pos && !self.src.is_char_boundary(safe_end) {
            safe_end -= 1;
        }
        &self.src[self.pos..safe_end]
    }

    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        self.skip_ws();
        // Skip optional `export` / `default` prefixes so standard React snippets work seamlessly.
        let _ = self.eat_keyword("export");
        let _ = self.eat_keyword("default");

        if self.eat_keyword("const") || self.eat_keyword("let") || self.eat_keyword("var") {
            return self.parse_binding_stmt();
        }
        if self.eat_keyword("function") {
            return self.parse_fn_decl();
        }
        if self.eat_keyword("return") {
            let expr = self.parse_expr()?;
            return Ok(Stmt::Return(expr));
        }
        let expr = self.parse_expr()?;
        Ok(Stmt::Expr(expr))
    }

    fn parse_binding_stmt(&mut self) -> Result<Stmt, String> {
        self.skip_ws();
        if self.eat_char('[') {
            let mut names = Vec::new();
            while !self.eof() && !self.eat_char(']') {
                names.push(self.parse_ident()?);
                if !self.eat_char(',') {
                    if !self.eat_char(']') {
                        return Err("expected ']' in array destructuring".to_owned());
                    }
                    break;
                }
            }
            if !self.eat_char('=') {
                return Err("expected '=' in destructuring binding".to_owned());
            }
            let value = self.parse_expr()?;
            return Ok(Stmt::LetArray { names, value });
        }
        if self.eat_char('{') {
            let mut names = Vec::new();
            while !self.eof() && !self.eat_char('}') {
                names.push(self.parse_ident()?);
                if !self.eat_char(',') {
                    if !self.eat_char('}') {
                        return Err("expected '}' in object destructuring".to_owned());
                    }
                    break;
                }
            }
            if !self.eat_char('=') {
                return Err("expected '=' in destructuring binding".to_owned());
            }
            let value = self.parse_expr()?;
            return Ok(Stmt::LetObject { names, value });
        }
        let name = self.parse_ident()?;
        if !self.eat_char('=') {
            return Err(format!("expected '=' after '{name}'"));
        }
        let value = self.parse_expr()?;
        Ok(Stmt::Let { name, value })
    }

    fn parse_fn_decl(&mut self) -> Result<Stmt, String> {
        let name = self.parse_ident()?;
        let params = self.parse_param_list()?;
        let body = self.parse_block_expr()?;
        Ok(Stmt::FnDecl { name, params, body })
    }

    fn parse_param_list(&mut self) -> Result<Vec<String>, String> {
        if !self.eat_char('(') {
            return Err("expected '(' for parameter list".to_owned());
        }
        let mut params = Vec::new();
        while !self.eof() && !self.eat_char(')') {
            params.push(self.parse_ident()?);
            if !self.eat_char(',') {
                if !self.eat_char(')') {
                    return Err("expected ')' after parameter list".to_owned());
                }
                break;
            }
        }
        Ok(params)
    }

    fn parse_block_expr(&mut self) -> Result<Expr, String> {
        if !self.eat_char('{') {
            return Err("expected '{' to start block".to_owned());
        }
        let mut stmts = Vec::new();
        self.skip_ws();
        while !self.eof() && !self.eat_char('}') {
            let start = self.pos;
            stmts.push(self.parse_stmt()?);
            self.eat_char(';');
            self.skip_ws();
            if self.pos == start {
                break;
            }
        }
        Ok(Expr::Block(stmts))
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_arrow_or_ternary()
    }

    fn parse_arrow_or_ternary(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        let saved = self.pos;
        if let Some(arrow) = self.try_parse_arrow()? {
            return Ok(arrow);
        }
        self.pos = saved;

        let cond = self.parse_nullish()?;
        if self.eat_char('?') {
            let then_expr = self.parse_expr()?;
            if !self.eat_char(':') {
                return Err("expected ':' in ternary expression".to_owned());
            }
            let else_expr = self.parse_expr()?;
            return Ok(Expr::Ternary {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            });
        }
        Ok(cond)
    }

    fn try_parse_arrow(&mut self) -> Result<Option<Expr>, String> {
        let saved = self.pos;
        // Single-param arrow: `x => ...`
        if self.peek().is_some_and(is_ident_start) {
            let ident = self.parse_ident()?;
            if self.eat_str("=>") {
                let body = self.parse_arrow_body()?;
                return Ok(Some(Expr::Arrow {
                    params: vec![ident],
                    body: Box::new(body),
                }));
            }
            self.pos = saved;
            return Ok(None);
        }
        // Parenthesized params: `() => ...` or `(a, b) => ...`
        if self.peek() == Some(b'(') {
            self.pos += 1;
            let mut params = Vec::new();
            let mut ok = true;
            self.skip_ws();
            if self.peek() != Some(b')') {
                loop {
                    self.skip_ws();
                    if !self.peek().is_some_and(is_ident_start) {
                        ok = false;
                        break;
                    }
                    params.push(self.parse_ident()?);
                    self.skip_ws();
                    if self.peek() == Some(b',') {
                        self.pos += 1;
                        continue;
                    }
                    break;
                }
            }
            self.skip_ws();
            if ok && self.peek() == Some(b')') {
                self.pos += 1;
                if self.eat_str("=>") {
                    let body = self.parse_arrow_body()?;
                    return Ok(Some(Expr::Arrow {
                        params,
                        body: Box::new(body),
                    }));
                }
            }
            self.pos = saved;
        }
        Ok(None)
    }

    fn parse_arrow_body(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        if self.peek() == Some(b'{') {
            self.parse_block_expr()
        } else {
            self.parse_expr()
        }
    }

    fn parse_nullish(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_or()?;
        while self.eat_str("??") {
            let right = self.parse_or()?;
            left = Expr::Binary {
                op: BinOp::Nullish,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_and()?;
        while self.eat_str("||") {
            let right = self.parse_and()?;
            left = Expr::Binary {
                op: BinOp::Or,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_equality()?;
        while self.eat_str("&&") {
            let right = self.parse_equality()?;
            left = Expr::Binary {
                op: BinOp::And,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_comparison()?;
        loop {
            let op = if self.eat_str("===") || self.eat_str("==") {
                BinOp::Eq
            } else if self.eat_str("!==") || self.eat_str("!=") {
                BinOp::Ne
            } else {
                break;
            };
            let right = self.parse_comparison()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_additive()?;
        loop {
            self.skip_ws();
            let op = if self.eat_str("<=") {
                BinOp::Le
            } else if self.eat_str(">=") {
                BinOp::Ge
            } else if self.peek() == Some(b'<') && self.peek_at(1) != Some(b'/') {
                self.pos += 1;
                BinOp::Lt
            } else if self.peek() == Some(b'>') && self.peek_at(1) != Some(b'=') {
                self.pos += 1;
                BinOp::Gt
            } else {
                break;
            };
            let right = self.parse_additive()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_multiplicative()?;
        loop {
            self.skip_ws();
            let op = match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    BinOp::Add
                }
                Some(b'-') => {
                    self.pos += 1;
                    BinOp::Sub
                }
                _ => break,
            };
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_power()?;
        loop {
            self.skip_ws();
            let op = match self.peek() {
                Some(b'*') if self.peek_at(1) != Some(b'*') => {
                    self.pos += 1;
                    BinOp::Mul
                }
                Some(b'/') if !matches!(self.peek_at(1), Some(b'/' | b'*')) => {
                    self.pos += 1;
                    BinOp::Div
                }
                Some(b'%') => {
                    self.pos += 1;
                    BinOp::Rem
                }
                _ => break,
            };
            let right = self.parse_power()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> Result<Expr, String> {
        let left = self.parse_unary()?;
        if self.eat_str("**") {
            let right = self.parse_power()?;
            return Ok(Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'!') => {
                self.pos += 1;
                Ok(Expr::Unary {
                    op: UnOp::Not,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Some(b'-') => {
                self.pos += 1;
                Ok(Expr::Unary {
                    op: UnOp::Neg,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            self.skip_ws();
            if self.eat_str("?.") {
                let property = self.parse_ident()?;
                expr = Expr::Member {
                    object: Box::new(expr),
                    property,
                    optional: true,
                };
            } else if self.peek() == Some(b'.') {
                self.pos += 1;
                let property = self.parse_ident()?;
                expr = Expr::Member {
                    object: Box::new(expr),
                    property,
                    optional: false,
                };
            } else if self.peek() == Some(b'[') {
                self.pos += 1;
                let index = self.parse_expr()?;
                if !self.eat_char(']') {
                    return Err("expected ']' after index expression".to_owned());
                }
                expr = Expr::Index {
                    object: Box::new(expr),
                    index: Box::new(index),
                };
            } else if self.peek() == Some(b'(') {
                self.pos += 1;
                let mut args = Vec::new();
                while !self.eof() && !self.eat_char(')') {
                    args.push(self.parse_expr()?);
                    if !self.eat_char(',') {
                        if !self.eat_char(')') {
                            return Err("expected ')' after call arguments".to_owned());
                        }
                        break;
                    }
                }
                expr = Expr::Call {
                    callee: Box::new(expr),
                    args,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err("unexpected end of input".to_owned());
        };
        match b {
            b'<' => self.parse_jsx_or_fragment(),
            b'(' => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                if !self.eat_char(')') {
                    return Err("expected ')'".to_owned());
                }
                Ok(inner)
            }
            b'[' => self.parse_array_literal(),
            b'{' => self.parse_object_literal(),
            b'"' | b'\'' => Ok(Expr::String(self.parse_string_literal()?)),
            b'`' => self.parse_template_literal(),
            b'0'..=b'9' => Ok(Expr::Number(self.parse_number_literal()?)),
            _ if is_ident_start(b) => {
                let ident = self.parse_ident()?;
                Ok(match ident.as_str() {
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    "null" | "undefined" => Expr::Null,
                    _ => Expr::Ident(ident),
                })
            }
            _ => Err(format!("unexpected token near '{}'", self.snippet())),
        }
    }

    fn parse_array_literal(&mut self) -> Result<Expr, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        while !self.eof() && !self.eat_char(']') {
            items.push(self.parse_expr()?);
            if !self.eat_char(',') {
                if !self.eat_char(']') {
                    return Err("expected ']' in array literal".to_owned());
                }
                break;
            }
        }
        Ok(Expr::Array(items))
    }

    fn parse_object_literal(&mut self) -> Result<Expr, String> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        while !self.eof() && !self.eat_char('}') {
            self.skip_ws();
            let key = if matches!(self.peek(), Some(b'"' | b'\'')) {
                self.parse_string_literal()?
            } else {
                self.parse_ident()?
            };
            let val = if self.eat_char(':') {
                self.parse_expr()?
            } else {
                // Shorthand `{ name }`
                Expr::Ident(key.clone())
            };
            entries.push((key, val));
            if !self.eat_char(',') {
                if !self.eat_char('}') {
                    return Err("expected '}' in object literal".to_owned());
                }
                break;
            }
        }
        Ok(Expr::Object(entries))
    }

    fn parse_string_literal(&mut self) -> Result<String, String> {
        self.skip_ws();
        let quote = self.bump().ok_or_else(|| "expected string".to_owned())?;
        let mut out = String::new();
        while let Some(b) = self.bump() {
            if b == quote {
                return Ok(out);
            }
            if b == b'\\' {
                let Some(esc) = self.bump() else {
                    break;
                };
                match esc {
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'\\' => out.push('\\'),
                    b'\'' => out.push('\''),
                    b'"' => out.push('"'),
                    other => out.push(other as char),
                }
            } else {
                self.pos -= 1;
                let ch = self.next_char()?;
                out.push(ch);
            }
        }
        if self.streaming {
            Ok(out)
        } else {
            Err("unterminated string literal".to_owned())
        }
    }

    fn parse_template_literal(&mut self) -> Result<Expr, String> {
        self.pos += 1; // '`'
        let mut parts = Vec::new();
        let mut literal = String::new();
        while !self.eof() {
            match self.peek() {
                Some(b'`') => {
                    self.pos += 1;
                    if !literal.is_empty() {
                        parts.push(TemplatePart::Literal(literal));
                    }
                    return Ok(Expr::Template(parts));
                }
                Some(b'\\') => {
                    self.pos += 1;
                    if let Some(esc) = self.bump() {
                        match esc {
                            b'n' => literal.push('\n'),
                            b't' => literal.push('\t'),
                            b'$' => literal.push('$'),
                            b'`' => literal.push('`'),
                            b'\\' => literal.push('\\'),
                            other => literal.push(other as char),
                        }
                    }
                }
                Some(b'$') if self.peek_at(1) == Some(b'{') => {
                    if !literal.is_empty() {
                        parts.push(TemplatePart::Literal(std::mem::take(&mut literal)));
                    }
                    self.pos += 2; // "${"
                    let expr = self.parse_expr()?;
                    if !self.eat_char('}') {
                        if self.streaming {
                            parts.push(TemplatePart::Expr(expr));
                            return Ok(Expr::Template(parts));
                        }
                        return Err("expected '}' in template literal".to_owned());
                    }
                    parts.push(TemplatePart::Expr(expr));
                }
                _ => {
                    let ch = self.next_char()?;
                    literal.push(ch);
                }
            }
        }
        if self.streaming {
            if !literal.is_empty() {
                parts.push(TemplatePart::Literal(literal));
            }
            Ok(Expr::Template(parts))
        } else {
            Err("unterminated template literal".to_owned())
        }
    }

    fn parse_number_literal(&mut self) -> Result<f64, String> {
        self.skip_ws();
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit() || b == b'_') {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') && self.peek_at(1).is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
            while self.peek().is_some_and(|b| b.is_ascii_digit() || b == b'_') {
                self.pos += 1;
            }
        }
        let raw = self.src[start..self.pos].replace('_', "");
        raw.parse::<f64>()
            .map_err(|_| format!("invalid number '{raw}'"))
    }

    fn next_char(&mut self) -> Result<char, String> {
        let ch = self.src[self.pos..]
            .chars()
            .next()
            .ok_or_else(|| "unexpected end of input".to_owned())?;
        self.pos += ch.len_utf8();
        Ok(ch)
    }

    fn parse_jsx_or_fragment(&mut self) -> Result<Expr, String> {
        if self.depth >= MAX_DEPTH {
            return Err("JSX nesting depth limit exceeded".to_owned());
        }
        self.depth += 1;
        let res = self.parse_jsx_inner();
        self.depth -= 1;
        res
    }

    fn parse_jsx_inner(&mut self) -> Result<Expr, String> {
        self.pos += 1; // '<'
        if self.peek() == Some(b'>') {
            self.pos += 1;
            let children = self.parse_jsx_children("")?;
            return Ok(Expr::Fragment(children));
        }
        let el = self.parse_jsx_element_after_lt()?;
        Ok(Expr::Jsx(el))
    }

    fn parse_jsx_element_after_lt(&mut self) -> Result<JsxElement, String> {
        let tag = self.parse_ident()?;
        let mut attrs = Vec::new();

        loop {
            self.skip_ws();
            if self.eof() {
                if self.streaming {
                    return Ok(JsxElement {
                        tag,
                        attrs,
                        children: Vec::new(),
                    });
                }
                return Err(format!("unclosed JSX tag <{tag}>"));
            }
            if self.starts_with("/>") {
                self.pos += 2;
                return Ok(JsxElement {
                    tag,
                    attrs,
                    children: Vec::new(),
                });
            }
            if self.peek() == Some(b'>') {
                self.pos += 1;
                break;
            }
            let attr_start = self.pos;
            let name = match self.parse_ident() {
                Ok(n) => n,
                Err(_) if self.streaming => {
                    return Ok(JsxElement {
                        tag,
                        attrs,
                        children: Vec::new(),
                    });
                }
                Err(err) => return Err(err),
            };
            self.skip_ws();
            let value = if self.peek() == Some(b'=') {
                self.pos += 1;
                self.skip_ws();
                match self.peek() {
                    Some(b'"' | b'\'') => Expr::String(self.parse_string_literal()?),
                    Some(b'{') => {
                        self.pos += 1;
                        let expr = match self.parse_expr() {
                            Ok(e) => e,
                            Err(_) if self.streaming => {
                                return Ok(JsxElement {
                                    tag,
                                    attrs,
                                    children: Vec::new(),
                                });
                            }
                            Err(err) => return Err(err),
                        };
                        if !self.eat_char('}') {
                            if self.streaming {
                                return Ok(JsxElement {
                                    tag,
                                    attrs,
                                    children: Vec::new(),
                                });
                            }
                            return Err(format!("expected '}}' closing prop '{name}'"));
                        }
                        expr
                    }
                    _ if self.streaming => {
                        return Ok(JsxElement {
                            tag,
                            attrs,
                            children: Vec::new(),
                        });
                    }
                    _ => return Err(format!("invalid prop value for '{name}'")),
                }
            } else {
                // Boolean shorthand prop `<Toggle disabled />`
                Expr::Bool(true)
            };
            attrs.push(JsxAttr { name, value });
            if self.pos == attr_start {
                break;
            }
        }

        let children = self.parse_jsx_children(&tag)?;
        Ok(JsxElement {
            tag,
            attrs,
            children,
        })
    }

    fn parse_jsx_children(&mut self, tag: &str) -> Result<Vec<JsxChild>, String> {
        let mut children = Vec::new();
        while !self.eof() {
            if self.starts_with("</") {
                self.pos += 2;
                self.skip_ws();
                if !tag.is_empty() {
                    let close_tag = self.parse_ident().unwrap_or_default();
                    if close_tag != tag && !self.streaming {
                        self.issues
                            .push(format!("mismatched closing tag </{close_tag}> for <{tag}>"));
                    }
                }
                self.skip_ws();
                let _ = self.eat_char('>');
                return Ok(children);
            }
            match self.peek() {
                Some(b'<') => {
                    let saved = self.pos;
                    match self.parse_jsx_or_fragment() {
                        Ok(Expr::Jsx(el)) => children.push(JsxChild::Element(el)),
                        Ok(Expr::Fragment(items)) => children.push(JsxChild::Fragment(items)),
                        Ok(_) => {}
                        Err(_) if self.streaming => {
                            // Streaming chunk ended mid-tag: auto-close parent cleanly.
                            self.pos = self.bytes.len();
                            return Ok(children);
                        }
                        Err(err) => {
                            self.issues.push(err);
                            if self.pos == saved {
                                self.pos += 1;
                            }
                        }
                    }
                }
                Some(b'{') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.eat_char('}') {
                        continue;
                    }
                    match self.parse_expr() {
                        Ok(expr) => {
                            if self.eat_char('}') {
                                children.push(JsxChild::Expr(expr));
                            } else if self.streaming {
                                self.pos = self.bytes.len();
                                return Ok(children);
                            } else {
                                self.issues
                                    .push("expected '}' after JSX expression".to_owned());
                            }
                        }
                        Err(_) if self.streaming => {
                            self.pos = self.bytes.len();
                            return Ok(children);
                        }
                        Err(err) => {
                            self.issues.push(err);
                            while !self.eof() && self.peek() != Some(b'}') {
                                self.pos += 1;
                            }
                            let _ = self.eat_char('}');
                        }
                    }
                }
                _ => {
                    let start = self.pos;
                    while !self.eof() && !matches!(self.peek(), Some(b'<' | b'{')) {
                        self.pos += 1;
                    }
                    let text = normalize_jsx_text(&self.src[start..self.pos]);
                    if !text.is_empty() {
                        children.push(JsxChild::Text(text));
                    }
                }
            }
        }
        if !self.streaming && !tag.is_empty() {
            self.issues.push(format!("unclosed JSX tag <{tag}>"));
        }
        Ok(children)
    }
}

fn normalize_jsx_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}
