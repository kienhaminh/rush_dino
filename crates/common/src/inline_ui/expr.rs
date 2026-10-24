//! The bounded expression language inside `{…}`: data and arithmetic, nothing that runs.
use serde_json::{Number, Value};

use super::{
    UiExpr, UiObjectEntry, MAX_UI_EXPRESSION_DEPTH, MAX_UI_LITERAL_ITEMS, MAX_UI_STRING_BYTES,
};

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Str(String),
    Ident(String),
    Punct(&'static str),
}

const PUNCTS: [&str; 26] = [
    "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "(", ")", "[", "]", "{", "}", ",", ":", ".",
    "?", "!", "+", "-", "*", "/", "%", "<", ">",
];

fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let chars = source.char_indices().collect::<Vec<_>>();
    let mut index = 0;
    while index < chars.len() {
        let (offset, ch) = chars[index];
        if ch.is_whitespace() {
            index += 1;
        } else if ch.is_ascii_digit()
            || (ch == '.'
                && chars
                    .get(index + 1)
                    .is_some_and(|(_, c)| c.is_ascii_digit()))
        {
            let start = offset;
            let mut end = index;
            let mut seen_exponent = false;
            while let Some(&(_, c)) = chars.get(end) {
                let exponent_sign = seen_exponent
                    && (c == '+' || c == '-')
                    && matches!(chars.get(end.wrapping_sub(1)), Some((_, 'e' | 'E')));
                if c.is_ascii_digit() || c == '.' || exponent_sign {
                    end += 1;
                } else if (c == 'e' || c == 'E') && !seen_exponent {
                    seen_exponent = true;
                    end += 1;
                } else {
                    break;
                }
            }
            let stop = chars.get(end).map_or(source.len(), |(o, _)| *o);
            let number = source[start..stop]
                .parse::<f64>()
                .map_err(|_| format!("invalid number {:?}", &source[start..stop]))?;
            tokens.push(Token::Num(number));
            index = end;
        } else if ch == '"' || ch == '\'' {
            let mut text = String::new();
            index += 1;
            loop {
                let Some(&(_, c)) = chars.get(index) else {
                    return Err("unterminated string".to_owned());
                };
                index += 1;
                if c == ch {
                    break;
                }
                if c == '\\' {
                    let Some(&(_, escaped)) = chars.get(index) else {
                        return Err("unterminated string".to_owned());
                    };
                    index += 1;
                    match escaped {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'u' => {
                            let hex = chars
                                .get(index..index + 4)
                                .map(|slice| slice.iter().map(|(_, c)| *c).collect::<String>())
                                .ok_or("invalid unicode escape")?;
                            let code = u32::from_str_radix(&hex, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .ok_or("invalid unicode escape")?;
                            text.push(code);
                            index += 4;
                        }
                        other => text.push(other),
                    }
                } else {
                    text.push(c);
                }
                if text.len() > MAX_UI_STRING_BYTES {
                    return Err(format!("string exceeds {MAX_UI_STRING_BYTES} bytes"));
                }
            }
            tokens.push(Token::Str(text));
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let mut end = index;
            while chars
                .get(end)
                .is_some_and(|(_, c)| c.is_alphanumeric() || *c == '_' || *c == '$')
            {
                end += 1;
            }
            let stop = chars.get(end).map_or(source.len(), |(o, _)| *o);
            tokens.push(Token::Ident(source[offset..stop].to_owned()));
            index = end;
        } else {
            let rest = &source[offset..];
            let punct = PUNCTS
                .iter()
                .find(|punct| rest.starts_with(**punct))
                .ok_or_else(|| format!("unexpected character {ch:?}"))?;
            tokens.push(Token::Punct(match *punct {
                "===" => "==",
                "!==" => "!=",
                other => other,
            }));
            index += punct.chars().count();
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
    depth: usize,
}

pub fn parse_expression(source: &str) -> Result<UiExpr, String> {
    let mut parser = Parser {
        tokens: tokenize(source)?,
        position: 0,
        depth: 0,
    };
    if parser.tokens.is_empty() {
        return Err("empty expression".to_owned());
    }
    let expr = parser.conditional()?;
    if let Some(token) = parser.peek() {
        return Err(format!("unexpected {token:?}"));
    }
    Ok(expr)
}

pub(crate) fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
        Value::Number(Number::from(number as i64))
    } else {
        Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn eat(&mut self, punct: &str) -> bool {
        if matches!(self.peek(), Some(Token::Punct(p)) if *p == punct) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, punct: &str) -> Result<(), String> {
        if self.eat(punct) {
            Ok(())
        } else {
            Err(format!("expected {punct:?}"))
        }
    }

    fn descend(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_UI_EXPRESSION_DEPTH {
            Err(format!(
                "expression nests deeper than {MAX_UI_EXPRESSION_DEPTH}"
            ))
        } else {
            Ok(())
        }
    }

    fn conditional(&mut self) -> Result<UiExpr, String> {
        self.descend()?;
        let test = self.binary(0)?;
        let expr = if self.eat("?") {
            let then = self.conditional()?;
            self.expect(":")?;
            let otherwise = self.conditional()?;
            UiExpr::Cond {
                test: Box::new(test),
                then: Box::new(then),
                otherwise: Box::new(otherwise),
            }
        } else {
            test
        };
        self.depth -= 1;
        Ok(expr)
    }

    fn binary(&mut self, level: usize) -> Result<UiExpr, String> {
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["==", "!="],
            &["<", "<=", ">", ">="],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        loop {
            let Some(Token::Punct(punct)) = self.peek() else {
                break;
            };
            let Some(operator) = operators.iter().find(|op| *op == punct) else {
                break;
            };
            let operator = (*operator).to_owned();
            self.position += 1;
            self.descend()?;
            let right = self.binary(level + 1)?;
            self.depth -= 1;
            left = UiExpr::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<UiExpr, String> {
        for operator in ["!", "-"] {
            if self.eat(operator) {
                self.descend()?;
                let argument = self.unary()?;
                self.depth -= 1;
                return Ok(UiExpr::Unary {
                    operator: operator.to_owned(),
                    argument: Box::new(argument),
                });
            }
        }
        if self.eat("+") {
            return self.unary();
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<UiExpr, String> {
        let mut expr = self.primary()?;
        loop {
            if self.eat(".") {
                let Some(Token::Ident(property)) = self.peek().cloned() else {
                    return Err("expected a property name".to_owned());
                };
                self.position += 1;
                expr = UiExpr::Member {
                    object: Box::new(expr),
                    property,
                };
            } else if self.eat("[") {
                let index = self.conditional()?;
                self.expect("]")?;
                expr = UiExpr::Index {
                    object: Box::new(expr),
                    index: Box::new(index),
                };
            } else if matches!(self.peek(), Some(Token::Punct("("))) {
                let UiExpr::Name { name } = expr else {
                    return Err("only named functions can be called".to_owned());
                };
                self.position += 1;
                let args = self.list(")")?;
                expr = UiExpr::Call {
                    function: name,
                    args,
                };
            } else {
                return Ok(expr);
            }
        }
    }

    fn list(&mut self, close: &str) -> Result<Vec<UiExpr>, String> {
        let mut items = Vec::new();
        while !self.eat(close) {
            items.push(self.conditional()?);
            if items.len() > MAX_UI_LITERAL_ITEMS {
                return Err(format!("list exceeds {MAX_UI_LITERAL_ITEMS} items"));
            }
            if !self.eat(",") {
                self.expect(close)?;
                break;
            }
        }
        Ok(items)
    }

    fn primary(&mut self) -> Result<UiExpr, String> {
        let token = self
            .peek()
            .cloned()
            .ok_or_else(|| "unexpected end of expression".to_owned())?;
        self.position += 1;
        match token {
            Token::Num(number) => Ok(UiExpr::lit(number_value(number))),
            Token::Str(text) => Ok(UiExpr::lit(text)),
            Token::Ident(name) => Ok(match name.as_str() {
                "true" => UiExpr::lit(true),
                "false" => UiExpr::lit(false),
                "null" | "undefined" => UiExpr::lit(Value::Null),
                _ => UiExpr::Name { name },
            }),
            Token::Punct("(") => {
                let expr = self.conditional()?;
                self.expect(")")?;
                Ok(expr)
            }
            Token::Punct("[") => {
                self.descend()?;
                let items = self.list("]")?;
                self.depth -= 1;
                Ok(UiExpr::Array { items })
            }
            Token::Punct("{") => {
                self.descend()?;
                let mut entries = Vec::new();
                while !self.eat("}") {
                    let key = match self.peek().cloned() {
                        Some(Token::Ident(key) | Token::Str(key)) => key,
                        _ => return Err("expected an object key".to_owned()),
                    };
                    self.position += 1;
                    self.expect(":")?;
                    let value = self.conditional()?;
                    entries.push(UiObjectEntry { key, value });
                    if entries.len() > MAX_UI_LITERAL_ITEMS {
                        return Err(format!("object exceeds {MAX_UI_LITERAL_ITEMS} entries"));
                    }
                    if !self.eat(",") {
                        self.expect("}")?;
                        break;
                    }
                }
                self.depth -= 1;
                Ok(UiExpr::Object { entries })
            }
            Token::Punct(punct) => Err(format!("unexpected {punct:?}")),
        }
    }
}
