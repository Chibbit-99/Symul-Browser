//! Bounded arithmetic for explicit address-bar calculator drafts.
//!
//! A draft belongs to the calculator only when its first byte is `=`.
//! This module never navigates or evaluates code. It returns display text,
//! not an address, and uses floating-point arithmetic with a fixed decimal
//! display precision; it is not an exact-decimal accounting engine.

/// Maximum raw input size, including the leading equals sign.
/// Native callers may use this to avoid copying overlong drafts.
pub const MAX_INPUT_BYTES: usize = 96;
const MAX_TOKENS: usize = 48;
const MAX_DEPTH: usize = 8;
const MAX_MAGNITUDE: f64 = 1_000_000_000_000.0;
const MAX_DISPLAY_BYTES: usize = 25;

#[derive(Debug, Eq, PartialEq)]
pub enum Calculation {
    /// The caller should leave normal address behavior unchanged.
    NotCalculator,
    /// The draft belongs to the calculator, but has no valid result.
    Invalid,
    /// Canonical display text: plain decimal, at most 10 fractional digits,
    /// no redundant zeros and no negative zero.
    Result(String),
}

/// Tell the UI whether a raw native draft starts in calculator mode.
/// This is deliberately not a trimmed-address check.
pub fn claims_input(input: &str) -> bool {
    calculator_body(input).is_some()
}

fn calculator_body(input: &str) -> Option<&str> {
    input.strip_prefix('=')
}

/// Parse one explicit calculator draft. Invalid drafts remain claimed by the
/// calculator so an input host need not treat them as searches or addresses.
pub fn calculate(input: &str) -> Calculation {
    let Some(expression) = calculator_body(input) else {
        return Calculation::NotCalculator;
    };
    if input.len() > MAX_INPUT_BYTES || !expression.is_ascii() {
        return Calculation::Invalid;
    }

    let mut parser = Parser {
        input: expression,
        offset: 0,
        tokens: 0,
    };
    match parser.expression(0) {
        Some(value) if parser.peek().is_none() => format_value(value),
        _ => Calculation::Invalid,
    }
}

fn bounded(value: f64) -> Option<f64> {
    (value.is_finite() && value.abs() <= MAX_MAGNITUDE).then_some(value)
}

fn format_value(value: f64) -> Calculation {
    let fixed = format!("{value:.10}");
    let canonical = fixed.trim_end_matches('0').trim_end_matches('.');
    let canonical = if canonical == "-0" { "0" } else { canonical };
    if canonical.len() > MAX_DISPLAY_BYTES {
        return Calculation::Invalid;
    }
    Calculation::Result(canonical.to_owned())
}

struct Parser<'a> {
    // Construction checks ASCII, so byte offsets are valid string boundaries.
    input: &'a str,
    offset: usize,
    tokens: usize,
}

impl Parser<'_> {
    fn byte(&self) -> Option<u8> {
        self.input.as_bytes().get(self.offset).copied()
    }

    fn peek(&mut self) -> Option<u8> {
        while matches!(self.byte(), Some(b' ' | b'\t')) {
            self.offset += 1;
        }
        self.byte()
    }

    fn count_token(&mut self) -> Option<()> {
        if self.tokens == MAX_TOKENS {
            return None;
        }
        self.tokens += 1;
        Some(())
    }

    fn symbol(&mut self) -> Option<()> {
        self.count_token()?;
        self.offset += 1;
        Some(())
    }

    fn expression(&mut self, depth: usize) -> Option<f64> {
        let mut value = self.term(depth)?;
        while let Some(operator @ (b'+' | b'-')) = self.peek() {
            self.symbol()?;
            let rhs = self.term(depth)?;
            let next = if operator == b'+' {
                value + rhs
            } else {
                value - rhs
            };
            value = bounded(next)?;
        }
        Some(value)
    }

    fn term(&mut self, depth: usize) -> Option<f64> {
        let mut value = self.factor(depth)?;
        while let Some(operator @ (b'*' | b'/')) = self.peek() {
            self.symbol()?;
            let rhs = self.factor(depth)?;
            if operator == b'/' && rhs == 0.0 {
                return None;
            }
            let next = if operator == b'*' {
                value * rhs
            } else {
                value / rhs
            };
            value = bounded(next)?;
        }
        Some(value)
    }

    fn factor(&mut self, depth: usize) -> Option<f64> {
        let mut negative = false;
        if let Some(sign @ (b'+' | b'-')) = self.peek() {
            self.symbol()?;
            negative = sign == b'-';
        }
        let value = if self.peek() == Some(b'(') {
            if depth == MAX_DEPTH {
                return None;
            }
            self.symbol()?;
            let value = self.expression(depth + 1)?;
            if self.peek() != Some(b')') {
                return None;
            }
            self.symbol()?;
            value
        } else {
            self.decimal()?
        };
        Some(if negative { -value } else { value })
    }

    fn decimal(&mut self) -> Option<f64> {
        let start = self.offset;
        let mut digits = self.digits();
        if self.byte() == Some(b'.') {
            self.offset += 1;
            digits += self.digits();
        }
        if digits == 0 {
            return None;
        }
        self.count_token()?;
        bounded(self.input.get(start..self.offset)?.parse().ok()?)
    }

    fn digits(&mut self) -> usize {
        let start = self.offset;
        while self.byte().is_some_and(|byte| byte.is_ascii_digit()) {
            self.offset += 1;
        }
        self.offset - start
    }
}
