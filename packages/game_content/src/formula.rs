//! Formulas: calculations kept as data. A person writes one as text, [`Formula::parse`] turns it into steps, and the game
//! runs the same steps in C++.
//!
//! Everything is a 64-bit number. A result that would divide by zero or grow too large is bad, unless `choose` leaves it out,
//! and a bad formula gives 0.

use crate::check::{elements, uuid_of, value_of};
use crate::types::{Class, FieldDef, FieldKind, TypeDef};
use crate::{MAX_INTEGER, Record, Release};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Number(f64),
    /// One of the inputs, by its place.
    Input(usize),
    /// Looks the last value up in one of the curves, by its place.
    Curve(usize),
    Power(u32),
    Add,
    Subtract,
    Multiply,
    Divide,
    Min,
    Max,
    Clamp,
    Floor,
    Ceil,
    Round,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Equal,
    NotEqual,
    Choose,
}

/// The steps with only a name, as packs write them.
const NAMED: [(&str, Step); 17] = [
    ("add", Step::Add),
    ("subtract", Step::Subtract),
    ("multiply", Step::Multiply),
    ("divide", Step::Divide),
    ("min", Step::Min),
    ("max", Step::Max),
    ("clamp", Step::Clamp),
    ("floor", Step::Floor),
    ("ceil", Step::Ceil),
    ("round", Step::Round),
    ("less", Step::Less),
    ("less_or_equal", Step::LessOrEqual),
    ("greater", Step::Greater),
    ("greater_or_equal", Step::GreaterOrEqual),
    ("equal", Step::Equal),
    ("not_equal", Step::NotEqual),
    ("choose", Step::Choose),
];

/// What a formula can call, besides its curves, and how many values each takes.
const FUNCTIONS: [(&str, usize, Step); 7] = [
    ("min", 2, Step::Min),
    ("max", 2, Step::Max),
    ("clamp", 3, Step::Clamp),
    ("floor", 1, Step::Floor),
    ("ceil", 1, Step::Ceil),
    ("round", 1, Step::Round),
    ("choose", 3, Step::Choose),
];

const MAX_LENGTH: usize = 2000;
const MAX_NESTING: usize = 32;
const MAX_POWER: u32 = 16;

/// The numbers of a curve. A level outside it counts as its first or last.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub first: f64,
    pub values: Vec<f64>,
}

impl Curve {
    fn at(&self, level: f64) -> Option<f64> {
        let last = self.values.len().checked_sub(1)? as f64;
        let place = level.floor() - self.first;
        let place = if place > 0.0 { place } else { 0.0 };
        let place = if place < last { place } else { last };
        self.values.get(place as usize).copied()
    }
}

/// A calculation that is ready to run.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula(Vec<Step>);

#[derive(Clone, Copy)]
struct Number {
    value: f64,
    bad: bool,
}

/// Half away from zero, written out so that every language takes the same steps.
fn round(x: f64) -> f64 {
    let whole = x.trunc();
    if (x - whole).abs() >= 0.5 {
        whole + if x < 0.0 { -1.0 } else { 1.0 }
    } else {
        whole
    }
}

fn power(mut base: f64, mut by: u32) -> f64 {
    let mut out = 1.0;
    while by > 0 {
        if by & 1 == 1 {
            out *= base;
        }
        by >>= 1;
        if by > 0 {
            base *= base;
        }
    }
    out
}

impl Formula {
    /// Reads a formula that may use these inputs and curves. The error continues a sentence about it.
    pub fn parse(text: &str, inputs: &[&str], curves: &[&str]) -> Result<Self, String> {
        if text.len() > MAX_LENGTH {
            return Err(format!("must have at most {MAX_LENGTH} characters"));
        }
        let mut parser = Parser {
            words: words(text),
            at: 0,
            inputs,
            curves,
            out: Vec::new(),
            depth: 0,
        };
        parser.compare()?;
        match parser.next() {
            None => Ok(Self(parser.out)),
            Some(word) => Err(format!("has \"{word}\" where it should end")),
        }
    }

    /// The result as a whole number of its last decimal place, rounded once. None when it is bad.
    pub fn run(&self, inputs: &[f64], curves: &[Curve], places: u32) -> Option<i64> {
        let mut stack: Vec<Number> = Vec::with_capacity(16);
        for step in &self.0 {
            let next = match *step {
                Step::Number(value) => Number { value, bad: false },
                Step::Input(n) => Number {
                    value: *inputs.get(n)?,
                    bad: false,
                },
                Step::Curve(n) => {
                    let a = stack.pop()?;
                    let found = curves.get(n)?.at(a.value);
                    Number {
                        value: found.unwrap_or(0.0),
                        bad: a.bad || found.is_none(),
                    }
                }
                Step::Power(_) | Step::Floor | Step::Ceil | Step::Round => {
                    let a = stack.pop()?;
                    let value = match *step {
                        Step::Power(by) => power(a.value, by),
                        Step::Floor => a.value.floor(),
                        Step::Ceil => a.value.ceil(),
                        _ => round(a.value),
                    };
                    Number { value, bad: a.bad }
                }
                Step::Clamp => {
                    let (high, low, x) = (stack.pop()?, stack.pop()?, stack.pop()?);
                    let raised = if x.value > low.value {
                        x.value
                    } else {
                        low.value
                    };
                    let value = if raised < high.value {
                        raised
                    } else {
                        high.value
                    };
                    Number {
                        value,
                        bad: x.bad || low.bad || high.bad,
                    }
                }
                Step::Choose => {
                    let (no, yes, test) = (stack.pop()?, stack.pop()?, stack.pop()?);
                    let chosen = if test.value != 0.0 { yes } else { no };
                    Number {
                        value: chosen.value,
                        bad: test.bad || chosen.bad,
                    }
                }
                _ => {
                    let (b, a) = (stack.pop()?, stack.pop()?);
                    two(*step, a, b)
                }
            };
            stack.push(if next.value.is_finite() {
                next
            } else {
                Number {
                    value: 0.0,
                    bad: true,
                }
            });
        }
        let result = stack.pop()?;
        let steps = round(result.value * power(10.0, places));
        // Written so that something that isn't a number is refused too.
        let fits = steps.abs() <= MAX_INTEGER as f64;
        (!result.bad && fits).then_some(steps as i64)
    }

    /// The steps as packs hold them: `input 0`, `number 3ff0000000000000`, `add`. A number is written as its bits, so both
    /// languages read the same one.
    pub(crate) fn packed(&self) -> Vec<String> {
        let one = |step: &Step| match step {
            Step::Number(value) => format!("number {:016x}", value.to_bits()),
            Step::Input(n) => format!("input {n}"),
            Step::Curve(n) => format!("curve {n}"),
            Step::Power(by) => format!("power {by}"),
            named => {
                let found = NAMED.iter().find(|(_, s)| s == named);
                found.map_or("", |(name, _)| name).to_string()
            }
        };
        self.0.iter().map(one).collect()
    }
}

fn two(step: Step, a: Number, b: Number) -> Number {
    let (x, y) = (a.value, b.value);
    let yes = |test: bool| if test { 1.0 } else { 0.0 };
    let mut bad = a.bad || b.bad;
    let value = match step {
        Step::Add => x + y,
        Step::Subtract => x - y,
        Step::Multiply => x * y,
        Step::Divide if y == 0.0 => {
            bad = true;
            0.0
        }
        Step::Divide => x / y,
        Step::Min => {
            if x < y {
                x
            } else {
                y
            }
        }
        Step::Max => {
            if x > y {
                x
            } else {
                y
            }
        }
        Step::Less => yes(x < y),
        Step::LessOrEqual => yes(x <= y),
        Step::Greater => yes(x > y),
        Step::GreaterOrEqual => yes(x >= y),
        Step::Equal => yes(x == y),
        _ => yes(x != y),
    };
    Number { value, bad }
}

/// The names, numbers and signs of a formula.
fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let start = at;
        let first = chars[at];
        at += 1;
        if first.is_whitespace() {
            continue;
        }
        let more: fn(char) -> bool = if first.is_ascii_alphabetic() || first == '_' {
            |c| c.is_ascii_alphanumeric() || c == '_'
        } else if first.is_ascii_digit() {
            |c| c.is_ascii_digit() || c == '.'
        } else if matches!(first, '<' | '>' | '=' | '!') {
            |c| c == '='
        } else {
            |_| false
        };
        while at < chars.len() && more(chars[at]) {
            at += 1;
        }
        out.push(chars[start..at].iter().collect());
    }
    out
}

struct Parser<'a> {
    words: Vec<String>,
    at: usize,
    inputs: &'a [&'a str],
    curves: &'a [&'a str],
    out: Vec<Step>,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> &str {
        self.words.get(self.at).map_or("", String::as_str)
    }

    fn next(&mut self) -> Option<String> {
        let word = self.words.get(self.at).cloned();
        self.at += 1;
        word
    }

    fn expect(&mut self, wanted: &str) -> Result<(), String> {
        match self.next() {
            Some(word) if word == wanted => Ok(()),
            Some(word) => Err(format!("has \"{word}\" where \"{wanted}\" should be")),
            None => Err(format!("ends where \"{wanted}\" should be")),
        }
    }

    /// Steps joined by the signs in `signs`, from left to right.
    fn joined(
        &mut self,
        signs: &[(&str, Step)],
        part: fn(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        part(self)?;
        while let Some((_, step)) = signs.iter().find(|(sign, _)| *sign == self.peek()) {
            self.at += 1;
            part(self)?;
            self.out.push(*step);
        }
        Ok(())
    }

    fn compare(&mut self) -> Result<(), String> {
        const SIGNS: [(&str, Step); 6] = [
            ("<", Step::Less),
            ("<=", Step::LessOrEqual),
            (">", Step::Greater),
            (">=", Step::GreaterOrEqual),
            ("==", Step::Equal),
            ("!=", Step::NotEqual),
        ];
        self.deeper(|p| {
            p.sum()?;
            if let Some((_, step)) = SIGNS.iter().find(|(sign, _)| *sign == p.peek()) {
                p.at += 1;
                p.sum()?;
                p.out.push(*step);
            }
            Ok(())
        })
    }

    fn deeper(&mut self, part: fn(&mut Self) -> Result<(), String>) -> Result<(), String> {
        if self.depth == MAX_NESTING {
            return Err(format!(
                "has more than {MAX_NESTING} parts inside each other"
            ));
        }
        self.depth += 1;
        part(self)?;
        self.depth -= 1;
        Ok(())
    }

    fn sum(&mut self) -> Result<(), String> {
        self.joined(&[("+", Step::Add), ("-", Step::Subtract)], Self::product)
    }

    fn product(&mut self) -> Result<(), String> {
        self.joined(&[("*", Step::Multiply), ("/", Step::Divide)], Self::power)
    }

    fn power(&mut self) -> Result<(), String> {
        if self.peek() == "-" {
            self.at += 1;
            self.out.push(Step::Number(0.0));
            self.deeper(Self::power)?;
            self.out.push(Step::Subtract);
            return Ok(());
        }
        self.value()?;
        if self.peek() == "^" {
            self.at += 1;
            let by = self.next().and_then(|w| w.parse().ok());
            let by = by.filter(|n| *n <= MAX_POWER).ok_or_else(|| {
                format!("can only raise to a whole number up to {MAX_POWER}; use a curve instead")
            })?;
            self.out.push(Step::Power(by));
        }
        Ok(())
    }

    fn value(&mut self) -> Result<(), String> {
        let word = self
            .next()
            .ok_or("ends where a value should be".to_string())?;
        if word == "(" {
            self.compare()?;
            return self.expect(")");
        }
        if word.starts_with(|c: char| c.is_ascii_digit()) {
            let number = word
                .parse()
                .map_err(|_| format!("has \"{word}\", which isn't a number"))?;
            self.out.push(Step::Number(number));
            return Ok(());
        }
        if !word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            return Err(format!("has \"{word}\" where a value should be"));
        }
        if self.peek() != "(" {
            let place = self.inputs.iter().position(|n| *n == word);
            let place = place.ok_or_else(|| format!("uses \"{word}\", which isn't an input"))?;
            self.out.push(Step::Input(place));
            return Ok(());
        }
        let function = FUNCTIONS.iter().find(|(name, ..)| *name == word);
        let (takes, step) = match function {
            Some((_, takes, step)) => (*takes, *step),
            None => {
                let place = self.curves.iter().position(|n| *n == word);
                let place = place
                    .ok_or_else(|| format!("uses \"{word}\", which isn't one of its curves"))?;
                (1, Step::Curve(place))
            }
        };
        self.expect("(")?;
        for n in 0..takes {
            if n > 0 {
                self.expect(",")?;
            }
            self.compare()?;
        }
        self.expect(")")?;
        self.out.push(step);
        Ok(())
    }
}

/// The fields of a type of formulas, by the names the core knows them by.
struct Parts<'a> {
    expression: &'a FieldDef,
    places: &'a FieldDef,
    inputs: (&'a FieldDef, &'a FieldDef),
    curves: (&'a FieldDef, &'a FieldDef, &'a FieldDef),
    cases: (&'a FieldDef, &'a FieldDef, &'a FieldDef),
    /// The input a value in a case is for, and the value.
    given: (&'a FieldDef, &'a FieldDef),
}

impl<'a> Parts<'a> {
    fn of(types: &'a [TypeDef], ty: &'a TypeDef) -> Option<Self> {
        let list = |shape: &'a TypeDef, name: &str| {
            let field = shape.field(name).filter(|f| f.is_list())?;
            Some((field, field.shape_in(types)?))
        };
        let named = |shape: &'a TypeDef| {
            shape
                .field("name")
                .filter(|f| f.kind == FieldKind::Text && !f.translated && f.repeat.is_none())
        };
        let number = |shape: &'a TypeDef, name: &str| {
            shape
                .field(name)
                .filter(|f| f.is_number() && f.repeat.is_none())
        };
        let (inputs, input) = list(ty, "inputs")?;
        let (curves, curve) = list(ty, "curves")?;
        let (cases, case) = list(ty, "cases")?;
        let (values, value) = list(case, "values")?;
        let one = |f: &&FieldDef, kind: FieldKind| f.kind == kind && f.repeat.is_none();
        Some(Self {
            expression: ty
                .field("expression")
                .filter(|f| one(f, FieldKind::Formula))?,
            places: ty.field("places").filter(|f| one(f, FieldKind::Integer))?,
            inputs: (inputs, named(input)?),
            curves: (
                curves,
                named(curve)?,
                curve.field("curve").filter(|f| one(f, FieldKind::Ref))?,
            ),
            cases: (cases, values, number(case, "expected")?),
            given: (
                value.field("input").filter(|f| {
                    one(f, FieldKind::Item) && f.items_of.as_deref() == Some("inputs")
                })?,
                number(value, "value")?,
            ),
        })
    }
}

/// Whether a type has the fields that formulas or curves need. The error continues a sentence about it.
pub(crate) fn type_fits(types: &[TypeDef], ty: &TypeDef) -> Result<(), String> {
    match ty.class {
        Class::Formula if Parts::of(types, ty).is_none() => Err(
            "a formula needs an expression, places, and lists of inputs, curves and cases with their parts"
                .into(),
        ),
        Class::Curve if curve_fields(ty).is_none() => {
            Err("a curve needs a first_level and a list of values".into())
        }
        _ => Ok(()),
    }
}

fn curve_fields(ty: &TypeDef) -> Option<(&FieldDef, &FieldDef)> {
    let first = ty
        .field("first_level")
        .filter(|f| f.kind == FieldKind::Integer && f.repeat.is_none())?;
    let values = ty
        .field("values")
        .filter(|f| f.is_number() && f.is_list())?;
    Some((first, values))
}

/// A stored number as the number it means.
fn meant(field: &FieldDef, value: &Value) -> Option<f64> {
    let places = u32::from(field.places.unwrap_or(match field.kind {
        FieldKind::Duration => 3,
        _ => 0,
    }));
    Some(value.as_i64()? as f64 / 10_i64.pow(places) as f64)
}

/// How one example of a formula went.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseResult {
    /// What it should give, and what it gives, as whole numbers of the last decimal place. None when the calculation is bad.
    pub expected: Option<i64>,
    pub found: Option<i64>,
}

impl CaseResult {
    /// The game uses 0 for a bad result.
    pub fn passes(&self) -> bool {
        self.expected == Some(self.found.unwrap_or(0))
    }
}

/// A formula record with everything it needs to run.
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub formula: Formula,
    /// The names of its inputs, in order.
    pub inputs: Vec<String>,
    pub curves: Vec<Curve>,
    pub places: u32,
    pub cases: Vec<CaseResult>,
}

impl Ready {
    /// The result for these inputs as people read it. None when it is bad.
    pub fn result(&self, inputs: &[f64]) -> Option<String> {
        self.formula
            .run(inputs, &self.curves, self.places)
            .map(|n| self.shown(n))
    }

    /// A whole number of the last decimal place as people read it.
    pub fn shown(&self, number: i64) -> String {
        crate::check::digits(number, self.places as usize)
    }
}

impl Release {
    /// The numbers of a curve record.
    pub fn curve(&self, record: &Record) -> Option<Curve> {
        let ty = self
            .type_by_id(record.type_id)
            .filter(|t| t.class == Class::Curve)?;
        let (first, values) = curve_fields(ty)?;
        let rows = value_of(record, values).map_or(&[][..], elements);
        Some(Curve {
            first: value_of(record, first).and_then(|v| meant(first, v))?,
            values: rows
                .iter()
                .map(|item| meant(values, &item["value"]))
                .collect::<Option<_>>()?,
        })
    }

    /// What is wrong with the calculation or the numbers of a formula or curve record.
    pub fn calculation_problems(&self, record: &Record) -> Vec<String> {
        problems(self, record)
    }

    /// Makes a formula record ready to run and runs its cases. None when the record isn't a formula; an error continues a
    /// sentence about it.
    pub fn formula(&self, record: &Record) -> Option<Result<Ready, String>> {
        let ty = self
            .type_by_id(record.type_id)
            .filter(|t| t.class == Class::Formula)?;
        Some(self.ready(record, &Parts::of(&self.types, ty)?))
    }

    fn ready(&self, record: &Record, parts: &Parts) -> Result<Ready, String> {
        fn rows<'a>(record: &'a Record, field: &'a FieldDef) -> &'a [Value] {
            value_of(record, field).map_or(&[], elements)
        }
        let inside = |row: &Value, field: &FieldDef| row["value"][field.id.to_string()].clone();
        let names = |list: &FieldDef, name: &FieldDef| -> Result<Vec<String>, String> {
            let mut out: Vec<String> = Vec::new();
            for row in rows(record, list) {
                let name = inside(row, name).as_str().unwrap_or_default().to_string();
                let taken = FUNCTIONS.iter().any(|(f, ..)| *f == name) || out.contains(&name);
                if taken || !crate::types::is_snake(&name) {
                    return Err(format!(
                        "needs names of its own in snake_case, and \"{name}\" isn't one"
                    ));
                }
                out.push(name);
            }
            Ok(out)
        };
        let inputs = names(parts.inputs.0, parts.inputs.1)?;
        let curve_names = names(parts.curves.0, parts.curves.1)?;
        let curves = rows(record, parts.curves.0)
            .iter()
            .map(|row| {
                let id = uuid_of(&inside(row, parts.curves.2));
                id.and_then(|id| self.curve(self.records.get(&id)?))
                    .filter(|c| !c.values.is_empty())
                    .ok_or_else(|| "uses a curve that has no numbers".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let text = value_of(record, parts.expression).and_then(Value::as_str);
        let formula = Formula::parse(
            text.unwrap_or_default(),
            &inputs.iter().map(String::as_str).collect::<Vec<_>>(),
            &curve_names.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
        let places = value_of(record, parts.places).and_then(Value::as_u64);
        let places = places.filter(|p| *p <= 6).unwrap_or(0) as u32;
        let ids: Vec<_> = rows(record, parts.inputs.0)
            .iter()
            .map(|r| r["id"].clone())
            .collect();
        let cases = rows(record, parts.cases.0).iter().map(|row| {
            // An input a case doesn't mention is 0.
            let mut given = vec![0.0; inputs.len()];
            for value in elements(&inside(row, parts.cases.1)) {
                let input = inside(value, parts.given.0);
                if let Some(place) = ids.iter().position(|id| *id == input) {
                    given[place] =
                        meant(parts.given.1, &inside(value, parts.given.1)).unwrap_or(0.0);
                }
            }
            let expected = meant(parts.cases.2, &inside(row, parts.cases.2));
            CaseResult {
                expected: expected.map(|n| round(n * power(10.0, places)) as i64),
                found: formula.run(&given, &curves, places),
            }
        });
        Ok(Ready {
            cases: cases.collect(),
            formula,
            inputs,
            curves,
            places,
        })
    }
}

/// What is wrong with a formula or a curve that its fields alone don't show.
pub(crate) fn problems(release: &Release, record: &Record) -> Vec<String> {
    match release.formula(record) {
        Some(Err(text)) => return vec![format!("the formula {text}")],
        Some(Ok(ready)) => {
            let shown = |n: Option<i64>| n.map_or("nothing".to_string(), |n| ready.shown(n));
            let failed = ready.cases.iter().enumerate();
            return failed
                .filter(|(_, case)| !case.passes())
                .map(|(n, case)| {
                    format!(
                        "case {} should give {}, and gives {}",
                        n + 1,
                        shown(case.expected),
                        shown(case.found)
                    )
                })
                .collect();
        }
        None => {}
    }
    let Some(curve) = release.curve(record) else {
        return Vec::new();
    };
    if curve.values.is_empty() {
        return vec!["it needs at least one number".into()];
    }
    let direction = release
        .type_by_id(record.type_id)
        .and_then(|t| t.field("direction"));
    let option = direction.and_then(|f| {
        let id = value_of(record, f).and_then(uuid_of)?;
        f.options.iter().find(|o| o.id == id)
    });
    let (word, wrong): (_, fn(&[f64]) -> bool) = match option.map(|o| o.name.as_str()) {
        Some("rises") => ("rise", |w| w[1] <= w[0]),
        Some("falls") => ("fall", |w| w[1] >= w[0]),
        _ => return Vec::new(),
    };
    let broken = curve.values.windows(2).position(wrong);
    broken
        .map(|n| {
            let level = curve.first + n as f64 + 1.0;
            format!("its numbers must {word} with every level, and level {level} doesn't")
        })
        .into_iter()
        .collect()
}
