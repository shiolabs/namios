//! What a line of a component holds, read by its shape from what a host or a program said, and shown.

use std::rc::Rc;

use serde_json::{Value, json};

use crate::program::{Field, Shape};
use crate::when;

#[derive(Clone, PartialEq, Debug)]
pub enum Val {
    Missing,
    /// Why there's none: it's shown, and goes on to every line that needs this one.
    Failed(Rc<str>),
    Text(Rc<str>),
    Number(f64),
    YesNo(bool),
    /// Unix seconds.
    Time(f64),
    Duration(f64),
    Bytes(f64),
    List(Rc<Vec<Val>>),
    /// A block's fields or a map's keys.
    Block(Rc<Vec<(String, Val)>>),
}

pub fn failed(why: impl Into<String>) -> Val {
    Val::Failed(why.into().into())
}

impl Val {
    pub fn text(s: impl AsRef<str>) -> Val {
        Val::Text(s.as_ref().into())
    }

    /// What `if` asks: false, missing, and nothing in it are no.
    pub fn is_there(&self) -> bool {
        match self {
            Val::Missing | Val::Failed(_) | Val::YesNo(false) => false,
            Val::Text(t) => !t.is_empty(),
            Val::List(l) => !l.is_empty(),
            Val::Block(b) => !b.is_empty(),
            _ => true,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Val::Number(n) | Val::Time(n) | Val::Duration(n) | Val::Bytes(n) => Some(*n),
            _ => None,
        }
    }

    /// Of the same sort as this, with another number.
    pub fn with(&self, n: f64) -> Val {
        match self {
            _ if !n.is_finite() => Val::Missing,
            Val::Time(_) => Val::Time(n),
            Val::Duration(_) => Val::Duration(n),
            Val::Bytes(_) => Val::Bytes(n),
            _ => Val::Number(n),
        }
    }

    pub fn field(&self, name: &str) -> Val {
        match self {
            Val::Block(b) => b.iter().find(|(k, _)| k == name).map_or(Val::Missing, |(_, v)| v.clone()),
            Val::Failed(_) => self.clone(),
            _ => Val::Missing,
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Val::Missing | Val::Failed(_) => Value::Null,
            Val::Text(t) => (**t).into(),
            Val::YesNo(b) => (*b).into(),
            Val::List(l) => l.iter().map(Val::json).collect(),
            Val::Block(b) => b.iter().map(|(k, v)| (k.clone(), v.json())).collect::<serde_json::Map<_, _>>().into(),
            Val::Number(n) | Val::Time(n) | Val::Duration(n) | Val::Bytes(n) if n.fract() == 0. && n.abs() < 9e15 => json!(*n as i64),
            Val::Number(n) | Val::Time(n) | Val::Duration(n) | Val::Bytes(n) => json!(n),
        }
    }

    /// As it's shown. None: there's nothing to show.
    pub fn shown(&self, now: f64) -> Option<String> {
        Some(match self {
            Val::Missing | Val::Failed(_) | Val::List(_) | Val::Block(_) => return None,
            Val::Text(t) => t.to_string(),
            Val::Number(n) => number(*n),
            Val::YesNo(b) => if *b { "Yes" } else { "No" }.into(),
            Val::Time(t) => when::shown(*t as i64, now as i64),
            Val::Duration(s) => duration(*s),
            Val::Bytes(b) => {
                let (by, unit) = byte_unit(*b);
                format!("{} {unit}", number(((b / by) * 10.).round() / 10.))
            }
        })
    }

    /// As a program is given it.
    pub fn argument(&self) -> String {
        match self {
            Val::Text(t) => t.to_string(),
            Val::YesNo(b) => b.to_string(),
            v => v.number().map(|n| if n.fract() == 0. { format!("{}", n as i64) } else { n.to_string() }).unwrap_or_default(),
        }
    }
}

pub fn number(n: f64) -> String {
    let s = format!("{n:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

pub fn byte_unit(most: f64) -> (f64, &'static str) {
    [(1e12, "TB"), (1e9, "GB"), (1e6, "MB"), (1e3, "kB")].into_iter().find(|(by, _)| most.abs() >= *by).unwrap_or((1., "bytes"))
}

fn duration(s: f64) -> String {
    let min = (s.max(0.) / 60.).floor() as i64;
    match (min / 1440, min / 60 % 24, min % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, 0, _) => "1 day".into(),
        (1, h, _) => format!("1 day {h} h"),
        (d, ..) => format!("{d} days"),
    }
}

/// `v` as its shape says it is, else what's wrong and where in it.
pub fn read(v: &Value, shape: &Shape, at: &str) -> Result<Val, String> {
    let here = if at.is_empty() { "the answer" } else { at };
    let wrong = || {
        let said: String = v.to_string().chars().take(40).collect();
        format!("{here} is {said}, not {}", shape.said())
    };
    // (Numbers are often sent as text.)
    let n = || v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|n: &f64| n.is_finite());
    Ok(match shape {
        _ if v.is_null() => return Err(format!("{here} is null: say optional after its shape")),
        Shape::Text | Shape::Image => match v {
            Value::String(s) => Val::text(s),
            Value::Number(n) => Val::text(n.to_string()),
            _ => return Err(wrong()),
        },
        Shape::Number => Val::Number(n().ok_or_else(wrong)?),
        Shape::Bytes => Val::Bytes(n().ok_or_else(wrong)?),
        Shape::Duration => Val::Duration(n().ok_or_else(wrong)?),
        Shape::YesNo => Val::YesNo(match v {
            Value::Bool(b) => *b,
            Value::String(s) if ["true", "yes"].contains(&&**s) => true,
            Value::String(s) if ["false", "no"].contains(&&**s) => false,
            _ => return Err(wrong()),
        }),
        Shape::Time => Val::Time(match (n(), v.as_str()) {
            // (Some count in milliseconds.)
            (Some(n), _) => if n.abs() > 1e11 { (n / 1000.).floor() } else { n },
            (None, Some(s)) => when::parse(s).ok_or_else(|| format!("{}. A time is 2026-12-27T14:05:00, with or without a zone, or Unix seconds", wrong()))? as f64,
            _ => return Err(wrong()),
        }),
        Shape::List(of) => {
            let l = v.as_array().ok_or_else(wrong)?;
            Val::List(Rc::new(l.iter().enumerate().map(|(i, v)| if v.is_null() { Ok(Val::Missing) } else { read(v, of, &format!("{at}[{i}]")) }).collect::<Result<_, _>>()?))
        }
        Shape::Map(of) => {
            let m = v.as_object().ok_or_else(wrong)?;
            Val::Block(Rc::new(m.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| Ok((k.clone(), read(v, of, &format!("{at}.{k}"))?))).collect::<Result<_, String>>()?))
        }
        Shape::Record(fields) => {
            let m = v.as_object().ok_or_else(wrong)?;
            Val::Block(Rc::new(fields.iter().map(|f| {
                let at = if at.is_empty() { f.name.clone() } else { format!("{at}.{}", f.name) };
                Ok((f.name.clone(), match m.get(&f.name) {
                    None | Some(Value::Null) if f.optional => Val::Missing,
                    None => return Err(format!("{here} has no {}: say optional after its shape if it can be missing", f.name)),
                    Some(v) => read(v, &f.shape, &at)?,
                }))
            }).collect::<Result<_, String>>()?))
        }
        Shape::Nothing | Shape::Any => Val::Missing,
    })
}

/// What a program printed: JSON, or a line for each item with tabs between its fields.
pub fn printed(out: &str, shape: &Shape) -> Result<Val, String> {
    if out.trim_start().starts_with(['[', '{']) && let Ok(v) = serde_json::from_str(out) {
        return read(&v, shape, "");
    }
    let line = |l: &str, n: usize, fields: &[Field]| -> Result<Val, String> {
        let had: Vec<&str> = l.split('\t').collect();
        if had.len() != fields.len() {
            return Err(format!("line {n} has {} values with tabs between, not the {} of its shape: {}", had.len(), fields.len(), l.chars().take(60).collect::<String>()));
        }
        Ok(Val::Block(Rc::new(fields.iter().zip(had).map(|(f, v)| {
            Ok((f.name.clone(), if v.is_empty() && f.optional { Val::Missing } else { read(&v.into(), &f.shape, &format!("line {n}: {}", f.name))? }))
        }).collect::<Result<_, String>>()?)))
    };
    let lines = || out.lines().filter(|l| !l.is_empty()).enumerate().map(|(i, l)| (i + 1, l));
    match shape {
        Shape::List(of) => Ok(Val::List(Rc::new(lines().map(|(n, l)| match &**of {
            Shape::Record(fields) => line(l, n, fields),
            one => read(&l.into(), one, &format!("line {n}")),
        }).collect::<Result<_, _>>()?))),
        Shape::Record(fields) => lines().next().map_or(Err("it printed nothing".into()), |(n, l)| line(l, n, fields)),
        Shape::Map(of) => Ok(Val::Block(Rc::new(lines().map(|(n, l)| {
            let (k, v) = l.split_once('\t').ok_or_else(|| format!("line {n} has no tab between a key and its value"))?;
            Ok((k.to_string(), read(&v.into(), of, &format!("line {n}"))?))
        }).collect::<Result<_, String>>()?))),
        one => read(&out.trim_end().into(), one, "what it printed"),
    }
}
