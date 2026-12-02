//! Parses and executes the control flow and expressions in Digital test data.
use super::{VectorFailure, VectorOutcome};
use crate::circuit::{mask, number};
use std::collections::{HashMap, HashSet};

// Match Digital's limit on a single loop. Keep parsing and evaluation
// recursion shallow even when a malformed file contains long expressions.
const MAX_ITERATIONS: i64 = 1 << 24;
const MAX_NESTING: usize = 64;
const MAX_EXPRESSION_TOKENS: usize = 256;

#[derive(Debug)]
pub(super) struct VectorTable<'a> {
    pub(super) columns: Vec<&'a str>,
    pub(super) initializers: Vec<Initializer<'a>>,
    declarations: HashMap<&'a str, Expression<'a>>,
    statements: Vec<Statement<'a>>,
}

#[derive(Debug)]
pub(super) enum Initializer<'a> {
    Signal(&'a str, u64),
    Memory(&'a str, u32, u64),
    Program(Vec<u64>),
}

#[derive(Debug)]
enum Statement<'a> {
    Row(Vec<Cell<'a>>),
    Loop {
        variable: &'a str,
        iterations: i64,
        body: Vec<Statement<'a>>,
    },
    While(Expression<'a>, Vec<Statement<'a>>),
    Assign(&'a str, Expression<'a>),
    ResetRandom,
}

#[derive(Debug)]
enum Cell<'a> {
    Value(Expression<'a>),
    Bits(u8, Expression<'a>),
    Special(Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Value {
    Number(u64),
    Clock,
    Any,
    HighImpedance,
}

#[derive(Debug)]
enum Expression<'a> {
    Integer(i64),
    Variable(&'a str),
    Unary(Prefix, Box<Self>),
    Binary(Infix, Box<Self>, Box<Self>),
    Call(Box<Builtin<'a>>),
}

#[derive(Clone, Copy, Debug)]
enum Prefix {
    Negate,
    Complement,
    Not,
}

impl Prefix {
    fn parse(token: &str) -> Option<Self> {
        match token {
            "-" => Some(Self::Negate),
            "~" => Some(Self::Complement),
            "!" => Some(Self::Not),
            _ => None,
        }
    }

    fn apply(self, value: i64) -> i64 {
        match self {
            Self::Negate => value.wrapping_neg(),
            Self::Complement => !value,
            Self::Not => i64::from(value == 0),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Infix {
    Or,
    Xor,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    ShiftLeft,
    ShiftRight,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

impl Infix {
    fn parse(token: &str) -> Option<(Self, u8)> {
        Some(match token {
            "|" => (Self::Or, 1),
            "^" => (Self::Xor, 2),
            "&" => (Self::And, 3),
            "=" | "==" => (Self::Equal, 4),
            "!=" => (Self::NotEqual, 4),
            "<" => (Self::Less, 5),
            "<=" => (Self::LessEqual, 5),
            ">" => (Self::Greater, 5),
            ">=" => (Self::GreaterEqual, 5),
            "<<" => (Self::ShiftLeft, 6),
            ">>" => (Self::ShiftRight, 6),
            "+" => (Self::Add, 7),
            "-" => (Self::Subtract, 7),
            "*" => (Self::Multiply, 8),
            "/" => (Self::Divide, 8),
            "%" => (Self::Remainder, 8),
            _ => return None,
        })
    }

    fn apply(self, left: i64, right: i64) -> Result<i64, String> {
        Ok(match self {
            Self::Or => left | right,
            Self::Xor => left ^ right,
            Self::And => left & right,
            Self::Equal => i64::from(left == right),
            Self::NotEqual => i64::from(left != right),
            Self::Less => i64::from(left < right),
            Self::LessEqual => i64::from(left <= right),
            Self::Greater => i64::from(left > right),
            Self::GreaterEqual => i64::from(left >= right),
            Self::ShiftLeft => left.wrapping_shl(right as u32),
            Self::ShiftRight => left.wrapping_shr(right as u32),
            Self::Add => left.wrapping_add(right),
            Self::Subtract => left.wrapping_sub(right),
            Self::Multiply => left.wrapping_mul(right),
            Self::Divide if right != 0 => left.wrapping_div(right),
            Self::Remainder if right != 0 => left.wrapping_rem(right),
            Self::Divide | Self::Remainder => return Err("division by zero".into()),
        })
    }
}

#[derive(Debug)]
enum Builtin<'a> {
    If {
        condition: Expression<'a>,
        when_true: Expression<'a>,
        when_false: Expression<'a>,
    },
    SignExtend {
        width: Expression<'a>,
        value: Expression<'a>,
    },
    Random(Expression<'a>),
}

#[derive(Clone, Copy)]
struct Random(u64);

impl Random {
    // Java Random uses a 48-bit linear congruential generator. Use a fixed
    // per-case seed so the CLI and all kernels exercise the same sequence.
    const INITIAL: Self = Self(0x5deece66d);

    fn next_word(&mut self) -> u64 {
        let mut next = || {
            self.0 = (self.0.wrapping_mul(0x5deece66d).wrapping_add(11)) & ((1 << 48) - 1);
            (self.0 >> 16) as i32
        };
        (i64::from(next()) << 32).wrapping_add(i64::from(next())) as u64
    }
}

impl Expression<'_> {
    fn eval(
        &self,
        variables: &[HashMap<&str, i64>],
        random: &mut Random,
        read_output: &impl Fn(&str) -> Result<i64, String>,
    ) -> Result<i64, String> {
        Ok(match self {
            Self::Integer(n) => *n,
            Self::Variable(name) => variables
                .iter()
                .rev()
                .find_map(|scope| scope.get(name).copied())
                .map_or_else(|| read_output(name), Ok)?,
            Self::Unary(operator, value) => {
                operator.apply(value.eval(variables, random, read_output)?)
            }
            Self::Binary(operator, left, right) => {
                let left = left.eval(variables, random, read_output)?;
                let right = right.eval(variables, random, read_output)?;
                operator.apply(left, right)?
            }
            Self::Call(builtin) => match builtin.as_ref() {
                Builtin::If {
                    condition,
                    when_true,
                    when_false,
                } => {
                    let branch = if condition.eval(variables, random, read_output)? == 0 {
                        when_false
                    } else {
                        when_true
                    };
                    branch.eval(variables, random, read_output)?
                }
                Builtin::SignExtend { width, value } => {
                    let width = width.eval(variables, random, read_output)?;
                    if !(0..=63).contains(&width) {
                        return Err(format!("signExt width {width} is outside 0..=63"));
                    }
                    let value = value.eval(variables, random, read_output)?;
                    let width_mask = if width == 0 {
                        0
                    } else {
                        mask(width as u8) as i64
                    };
                    let low = value & width_mask;
                    if value & 1i64.wrapping_shl((width - 1) as u32) != 0 {
                        low | !width_mask
                    } else {
                        low
                    }
                }
                Builtin::Random(limit) => {
                    let word = random.next_word();
                    let limit = limit.eval(variables, random, read_output)? as u64;
                    word.checked_rem(limit)
                        .ok_or("random limit must be nonzero")? as i64
                }
            },
        })
    }
}

fn digital_number(text: &str) -> Option<u64> {
    if let Some((value, fraction)) = text.split_once(':') {
        let fraction = fraction.parse::<i32>().ok()?.unsigned_abs();
        let value = value.parse::<f64>().ok()?;
        let scale = 1i64.wrapping_shl(fraction) as f64;
        return Some((value.mul_add(scale, 0.5).floor() as i64) as u64);
    }
    if text.contains('.') {
        if let Some(double) = text.strip_suffix(['d', 'D']) {
            return double.parse::<f64>().ok().map(f64::to_bits);
        }
        return text
            .parse::<f32>()
            .ok()
            .map(|value| value.to_bits() as i32 as u64);
    }
    if let Some(octal) = text
        .strip_prefix('0')
        .filter(|s| !s.is_empty() && s.as_bytes()[0].is_ascii_digit())
    {
        return u64::from_str_radix(octal, 8).ok();
    }
    number(text)
}

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    line: usize,
}

// O(B) time and space for B source bytes. Lines keep their original numbers.
fn tokenize<'a>(lines: impl Iterator<Item = (usize, &'a str)>) -> Vec<Token<'a>> {
    let mut tokens = Vec::new();
    for (line, mut text) in lines {
        loop {
            text = text.trim_start();
            let Some(first) = text.chars().next() else {
                break;
            };
            let is_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
            let end = if first.is_ascii_digit() || first == '.' {
                text.find(|character| !is_word(character) && !matches!(character, '.' | ':'))
                    .unwrap_or(text.len())
            } else if is_word(first) {
                text.find(|character| !is_word(character))
                    .unwrap_or(text.len())
            } else {
                match text.as_bytes() {
                    [b'<', b'<' | b'=', ..] | [b'>', b'>' | b'=', ..] | [b'!' | b'=', b'=', ..] => {
                        2
                    }
                    _ => first.len_utf8(),
                }
            };
            let (token, rest) = text.split_at(end);
            tokens.push(Token { text: token, line });
            text = rest;
        }
        tokens.push(Token { text: "\n", line });
    }
    tokens
}

struct Parser<'a, 'columns> {
    tokens: Vec<Token<'a>>,
    next: usize,
    parsed_rows: usize,
    columns: &'columns [&'a str],
    initializers: Vec<Initializer<'a>>,
    declarations: HashMap<&'a str, Expression<'a>>,
    random: Random,
}

impl<'a> Parser<'a, '_> {
    fn peek(&self) -> &'a str {
        self.tokens.get(self.next).map_or("", |token| token.text)
    }

    fn take(&mut self) -> &'a str {
        let token = self.peek();
        self.next += usize::from(!token.is_empty());
        token
    }

    fn error(&self, message: impl std::fmt::Display) -> String {
        let token = self.tokens.get(self.next).or_else(|| self.tokens.last());
        format!("line {}: {message}", token.map_or(1, |token| token.line))
    }

    fn expect(&mut self, expected: &str) -> Result<(), String> {
        if self.peek() != expected {
            return Err(self.error(format_args!("expected '{expected}'")));
        }
        self.take();
        Ok(())
    }

    fn expression(&mut self) -> Result<Expression<'a>, String> {
        let end = self.next.saturating_add(MAX_EXPRESSION_TOKENS);
        self.expression_at(1, end)
    }

    fn expression_at(&mut self, minimum: u8, end: usize) -> Result<Expression<'a>, String> {
        if self.next >= end {
            return Err(self.error("test expression is too long"));
        }
        let token = self.take();
        let mut left = match token {
            "(" => {
                let expression = self.expression_at(1, end)?;
                self.expect(")")?;
                expression
            }
            token if let Some(operator) = Prefix::parse(token) => {
                let expression = self.expression_at(9, end)?;
                Expression::Unary(operator, Box::new(expression))
            }
            token => match digital_number(token) {
                Some(value) => Expression::Integer(value as i64),
                None if identifier(token) && self.peek() == "(" => self.call(token, end)?,
                None if identifier(token) => Expression::Variable(token),
                None => return Err(self.error(format_args!("invalid expression value '{token}'"))),
            },
        };
        loop {
            let Some((operator, binding)) = Infix::parse(self.peek()) else {
                return Ok(left);
            };
            if binding < minimum {
                return Ok(left);
            }
            self.take();
            let right = self.expression_at(binding + 1, end)?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
    }

    fn call(&mut self, name: &'a str, end: usize) -> Result<Expression<'a>, String> {
        let builtin = match name {
            "ite" => Builtin::If {
                condition: self.argument("(", end)?,
                when_true: self.argument(",", end)?,
                when_false: self.argument(",", end)?,
            },
            "signExt" => Builtin::SignExtend {
                width: self.argument("(", end)?,
                value: self.argument(",", end)?,
            },
            "random" => Builtin::Random(self.argument("(", end)?),
            _ => return Err(self.error(format_args!("unknown test function '{name}'"))),
        };
        self.expect(")")?;
        Ok(Expression::Call(Box::new(builtin)))
    }

    fn argument(&mut self, delimiter: &str, end: usize) -> Result<Expression<'a>, String> {
        self.expect(delimiter)?;
        self.expression_at(1, end)
    }

    fn constant(&mut self) -> Result<i64, String> {
        let expression = self.expression()?;
        expression
            .eval(&[], &mut self.random, &|name| {
                Err(format!("unknown variable '{name}'"))
            })
            .map_err(|error| self.error(error))
    }

    fn name(&mut self) -> Result<&'a str, String> {
        let name = self.take();
        if !identifier(name) {
            return Err(self.error("expected a name"));
        }
        Ok(name)
    }

    fn literal(&mut self) -> Result<u64, String> {
        let token = self.take();
        let value = if token == "-" {
            digital_number(self.take()).map(u64::wrapping_neg)
        } else {
            digital_number(token)
        };
        value.ok_or_else(|| self.error(format_args!("invalid numeric literal '{token}'")))
    }

    fn initializer(&mut self) -> Result<Initializer<'a>, String> {
        match self.take() {
            "program" => {
                self.expect("(")?;
                let mut words = Vec::new();
                loop {
                    while self.peek() == "\n" {
                        self.take();
                    }
                    words.push(self.literal()?);
                    if self.peek() != "," {
                        break;
                    }
                    self.take();
                }
                self.expect(")")?;
                Ok(Initializer::Program(words))
            }
            "init" => {
                let name = self.name()?;
                self.expect("=")?;
                let value = self.literal()?;
                self.expect(";")?;
                Ok(Initializer::Signal(name, value))
            }
            _ => {
                let name = self.name()?;
                self.expect("(")?;
                let address = u32::try_from(self.literal()?)
                    .map_err(|_| self.error("memory address must fit in 32 bits"))?;
                self.expect(")")?;
                self.expect("=")?;
                let value = self.literal()?;
                self.expect(";")?;
                Ok(Initializer::Memory(name, address, value))
            }
        }
    }

    fn rows(&mut self, depth: usize, end: Option<&str>) -> Result<Vec<Statement<'a>>, String> {
        if depth > MAX_NESTING {
            return Err(self.error("test loops are nested too deeply"));
        }
        let mut statements = Vec::new();
        loop {
            match self.peek() {
                "\n" => {
                    self.take();
                }
                "" if end.is_none() => return Ok(statements),
                "" => return Err(self.error(format_args!("expected 'end {}'", end.unwrap()))),
                "end" => {
                    self.take();
                    let block = end.ok_or_else(|| self.error("'end' without a matching block"))?;
                    self.expect(block)?;
                    return Ok(statements);
                }
                "let" | "declare" => {
                    let assigns = self.take() == "let";
                    let name = self.name()?;
                    self.expect("=")?;
                    let expression = self.expression()?;
                    self.expect(";")?;
                    if assigns {
                        statements.push(Statement::Assign(name, expression));
                    } else if self.declarations.insert(name, expression).is_some() {
                        return Err(self.error(format_args!("output '{name}' is declared twice")));
                    }
                }
                "init" | "memory" | "program" => {
                    let initializer = self.initializer()?;
                    self.initializers.push(initializer);
                }
                "resetRandom" => {
                    self.take();
                    self.expect(";")?;
                    statements.push(Statement::ResetRandom);
                }
                "while" => {
                    self.take();
                    self.expect("(")?;
                    let condition = self.expression()?;
                    self.expect(")")?;
                    let body = self.rows(depth + 1, Some("while"))?;
                    statements.push(Statement::While(condition, body));
                }
                "loop" | "repeat" => {
                    let loop_block = self.take() == "loop";
                    self.expect("(")?;
                    let variable = if loop_block {
                        let name = self.name()?;
                        self.expect(",")?;
                        name
                    } else {
                        "n"
                    };
                    let iterations = self.constant()?;
                    if iterations > MAX_ITERATIONS {
                        return Err(self.error(format_args!("loop count exceeds {MAX_ITERATIONS}")));
                    }
                    self.expect(")")?;
                    let body = if loop_block {
                        self.rows(depth + 1, Some("loop"))?
                    } else {
                        vec![self.row()?]
                    };
                    statements.push(Statement::Loop {
                        variable,
                        iterations,
                        body,
                    });
                }
                _ => statements.push(self.row()?),
            }
        }
    }

    fn row(&mut self) -> Result<Statement<'a>, String> {
        self.parsed_rows += 1;
        let step = self.parsed_rows;
        let mut cells = Vec::new();
        let mut width = 0;
        while !matches!(self.peek(), "" | "\n") {
            match self.take() {
                "bits" => {
                    self.expect("(")?;
                    let count = self.constant()?;
                    if !(1..=64).contains(&count) {
                        return Err(self.error("bits() width must be between 1 and 64"));
                    }
                    self.expect(",")?;
                    cells.push(Cell::Bits(count as u8, self.expression()?));
                    self.expect(")")?;
                    width += count as usize;
                }
                "(" => {
                    cells.push(Cell::Value(self.expression()?));
                    self.expect(")")?;
                    width += 1;
                }
                token @ ("C" | "c" | "X" | "x" | "Z" | "z") => {
                    let value = match token {
                        "C" | "c" => Value::Clock,
                        "X" | "x" => Value::Any,
                        _ => Value::HighImpedance,
                    };
                    cells.push(Cell::Special(value));
                    width += 1;
                }
                token => {
                    let value = if token == "-" {
                        digital_number(self.take()).map(u64::wrapping_neg)
                    } else {
                        digital_number(token)
                    };
                    let Some(value) = value else {
                        let pin = self.columns.get(width).copied().unwrap_or("extra column");
                        return Err(format!(
                            "step {step}: '{token}' is not a number for pin '{pin}'"
                        ));
                    };
                    cells.push(Cell::Value(Expression::Integer(value as i64)));
                    width += 1;
                }
            }
        }
        if width != self.columns.len() {
            return Err(format!(
                "step {step}: expected {} values, found {width}",
                self.columns.len()
            ));
        }
        self.take();
        Ok(Statement::Row(cells))
    }
}

fn identifier(word: &str) -> bool {
    let mut bytes = word.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

// For B source bytes, parsing costs expected O(B) time and O(B) space.
// Loop bodies are stored once and expanded only when rows are run.
pub(super) fn parse_table(text: &str) -> Result<VectorTable<'_>, String> {
    let mut lines = text.lines().enumerate().filter_map(|(index, line)| {
        let content = line.split_once('#').map_or(line, |(before, _)| before);
        (!content.trim().is_empty()).then_some((index + 1, content))
    });
    let Some((_, header)) = lines.next() else {
        return Err("the test data is empty".into());
    };
    let columns: Vec<_> = header.split_whitespace().collect();
    let mut seen = HashSet::with_capacity(columns.len());
    for column in &columns {
        if !seen.insert(*column) {
            return Err(format!("column '{column}' appears twice"));
        }
    }
    let mut parser = Parser {
        tokens: tokenize(lines),
        next: 0,
        parsed_rows: 0,
        columns: &columns,
        initializers: Vec::new(),
        declarations: HashMap::new(),
        random: Random::INITIAL,
    };
    let statements = parser.rows(0, None)?;
    if statements.is_empty() {
        return Err("the test data has no rows".into());
    }
    let Parser {
        initializers,
        declarations,
        ..
    } = parser;
    Ok(VectorTable {
        columns,
        initializers,
        declarations,
        statements,
    })
}

type RowResult = Result<Option<VectorFailure>, String>;

pub(super) trait Target {
    fn read_output(&self, name: &str) -> Result<i64, String>;

    fn drive_row(
        &mut self,
        step: usize,
        row: &[Value],
        declared: impl FnMut(&Self, &str) -> Result<i64, String>,
    ) -> RowResult;
}

#[cfg(test)]
impl<F: FnMut(usize, &[Value]) -> RowResult> Target for F {
    fn read_output(&self, name: &str) -> Result<i64, String> {
        Err(format!("unknown variable '{name}'"))
    }

    fn drive_row(
        &mut self,
        step: usize,
        row: &[Value],
        _: impl FnMut(&Self, &str) -> Result<i64, String>,
    ) -> RowResult {
        self(step, row)
    }
}

struct Run<'a, 'table, T> {
    variables: Vec<HashMap<&'a str, i64>>,
    declarations: &'table HashMap<&'a str, Expression<'a>>,
    random: Random,
    row: Vec<Value>,
    step: usize,
    target: T,
}

impl<'a, T: Target> Run<'a, '_, T> {
    fn eval(&mut self, expression: &Expression<'_>) -> Result<i64, String> {
        expression.eval(&self.variables, &mut self.random, &|name| {
            self.target.read_output(name)
        })
    }

    // For V visited statements, K emitted cells and E evaluated expression nodes,
    // costs expected O(V + K + E * D) time, excluding target costs and hashing names.
    // Scratch is O(D + W + B) for nesting D, row width W and B active bindings.
    fn execute(&mut self, statements: &[Statement<'a>]) -> RowResult {
        for statement in statements {
            match statement {
                Statement::Loop {
                    variable,
                    iterations,
                    body,
                } => {
                    if body.is_empty() {
                        continue;
                    }
                    self.variables.push(HashMap::new());
                    for i in 0..*iterations {
                        self.variables.last_mut().unwrap().insert(variable, i);
                        if let Some(failure) = self.execute(body)? {
                            return Ok(Some(failure));
                        }
                    }
                    self.variables.pop();
                }
                Statement::While(condition, body) => {
                    let mut iterations = 0;
                    while self.eval(condition)? != 0 {
                        if iterations == MAX_ITERATIONS {
                            return Err(format!("while loop exceeds {MAX_ITERATIONS} iterations"));
                        }
                        iterations += 1;
                        if let Some(failure) = self.execute(body)? {
                            return Ok(Some(failure));
                        }
                    }
                }
                Statement::Assign(variable, expression) => {
                    let value = self.eval(expression)?;
                    self.variables.last_mut().unwrap().insert(variable, value);
                }
                Statement::ResetRandom => self.random = Random::INITIAL,
                Statement::Row(cells) => {
                    self.step = self.step.checked_add(1).ok_or("too many test rows")?;
                    self.row.clear();
                    for cell in cells {
                        let (expression, bit_count) = match cell {
                            Cell::Value(expression) => (expression, None),
                            Cell::Bits(count, expression) => (expression, Some(*count)),
                            Cell::Special(value) => {
                                self.row.push(*value);
                                continue;
                            }
                        };
                        let value = self
                            .eval(expression)
                            .map_err(|error| format!("step {}: {error}", self.step))?
                            as u64;
                        if let Some(count) = bit_count {
                            self.row.extend(
                                (0..count)
                                    .rev()
                                    .map(|bit| Value::Number((value >> bit) & 1)),
                            );
                        } else {
                            self.row.push(Value::Number(value));
                        }
                    }
                    let root = &self.variables[..1];
                    let random = &mut self.random;
                    let declared = |target: &T, name: &str| {
                        self.declarations[name].eval(root, random, &|name| target.read_output(name))
                    };
                    if let Some(failure) = self.target.drive_row(self.step, &self.row, declared)? {
                        return Ok(Some(failure));
                    }
                }
            }
        }
        Ok(None)
    }
}

impl VectorTable<'_> {
    pub(super) fn declares(&self, name: &str) -> bool {
        self.declarations.contains_key(name)
    }

    pub(super) fn run(&self, target: impl Target) -> Result<VectorOutcome, String> {
        let mut run = Run {
            variables: vec![HashMap::new()],
            declarations: &self.declarations,
            random: Random::INITIAL,
            row: Vec::with_capacity(self.columns.len()),
            step: 0,
            target,
        };
        match run.execute(&self.statements)? {
            Some(failure) => Ok(VectorOutcome::Failed(failure)),
            None if run.step == 0 => Err("the test data has no rows".into()),
            None => Ok(VectorOutcome::Passed { steps: run.step }),
        }
    }
}
