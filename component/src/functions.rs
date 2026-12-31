//! std's functions (nami/src/lang/component/program.rs has what each takes and gives, and the
//! checker has seen to it). One of a missing value is missing; one of a failed one has failed.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::value::{Val, failed};
use crate::when;

fn order(a: &Val, b: &Val) -> Ordering {
    match (a, b) {
        (Val::Text(a), Val::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)),
        (Val::YesNo(a), Val::YesNo(b)) => a.cmp(b),
        _ => a.number().partial_cmp(&b.number()).unwrap_or(Ordering::Equal),
    }
}

/// `fields`: the names among what it's given, in their places; the others are "".
pub fn call(name: &str, args: &[Val], fields: &[&str], now: f64) -> Val {
    if let Some(f) = args.iter().find(|a| matches!(a, Val::Failed(_))) {
        return f.clone();
    }
    let missing = |i: usize| matches!(args.get(i), Some(Val::Missing));
    match name {
        "logic.equal" => return Val::YesNo(args[0] == args[1] || args[0].number().is_some() && args[0].number() == args[1].number()),
        "logic.choose" if !missing(0) => return args[if args[0] == Val::YesNo(true) { 1 } else { 2 }].clone(),
        _ if args.iter().zip(fields).any(|(a, f)| *a == Val::Missing && f.is_empty()) => return Val::Missing,
        _ => {}
    }
    let n = |i: usize| args.get(i).and_then(Val::number).unwrap_or(0.);
    let yes = |i: usize| args.get(i) == Some(&Val::YesNo(true));
    let text = |i: usize| match args.get(i) { Some(Val::Text(t)) => &**t, _ => "" };
    let list = || match &args[0] { Val::List(l) => l.clone(), _ => Rc::new(Vec::new()) };
    let field = |i: usize| fields.get(i).copied().unwrap_or("");
    // An item's own value, or its field's.
    let of = |v: &Val| if field(1).is_empty() { v.clone() } else { v.field(field(1)) };
    let kept = |keep: &dyn Fn(&Val) -> bool| Val::List(Rc::new(list().iter().filter(|v| keep(&of(v))).cloned().collect()));
    let sorted = |down: bool| {
        let mut l: Vec<Val> = list().iter().filter(|v| of(v) != Val::Missing).cloned().collect();
        l.sort_by(|a, b| if down { order(&of(b), &of(a)) } else { order(&of(a), &of(b)) });
        l
    };
    let count = |i: usize| n(i).max(0.) as usize;
    match name {
        // (Its address: the desktop asks for the picture as it draws it.)
        "fetch.image" => args[0].clone(),
        "list.count" => Val::Number(list().len() as f64),
        "list.fill" => Val::List(Rc::new(list().iter().map(|v| match v {
            Val::Block(b) => {
                let other = v.field(field(2));
                Val::Block(Rc::new(b.iter().map(|(k, x)| (k.clone(), if k == field(1) && *x == Val::Missing { other.clone() } else { x.clone() })).collect()))
            }
            v => v.clone(),
        }).collect())),
        "list.field" => Val::List(Rc::new(list().iter().map(of).filter(|v| *v != Val::Missing).collect())),
        "list.move" => {
            let mut l = list().to_vec();
            if let (Some(from), Some(to)) = (l.iter().position(|v| *v == args[1]), l.iter().position(|v| *v == args[2])) {
                let one = l.remove(from);
                l.insert(to, one);
            }
            Val::List(Rc::new(l))
        }
        "list.order" => {
            let Val::List(values) = &args[2] else { return args[0].clone() };
            let mut l = list().to_vec();
            l.sort_by_key(|v| values.iter().position(|x| *x == of(v)).unwrap_or(usize::MAX));
            Val::List(Rc::new(l))
        }
        "list.first" => Val::List(Rc::new(list().iter().take(count(1)).cloned().collect())),
        "list.last" => {
            let l = list();
            Val::List(Rc::new(l[l.len().saturating_sub(count(1))..].to_vec()))
        }
        "list.from" => kept(&|v| *v != Val::Missing && order(v, &args[2]) != Ordering::Less),
        "list.until" => kept(&|v| *v != Val::Missing && order(v, &args[2]) == Ordering::Less),
        "list.where" => kept(&|v| *v == args[2]),
        "list.without" => kept(&|v| *v != args[2]),
        "map.get" => args[0].field(&args[1].argument()),
        "list.item" => count(1).checked_sub(1).and_then(|i| list().get(i).cloned()).unwrap_or(Val::Missing),
        "list.sort" => Val::List(Rc::new(sorted(false))),
        "list.sort-down" => Val::List(Rc::new(sorted(true))),
        "list.min" => sorted(false).first().map_or(Val::Missing, of),
        "list.max" => sorted(true).first().map_or(Val::Missing, of),
        "list.sum" => {
            let all = sorted(false);
            all.first().map_or(Val::Number(0.), |v| of(v).with(all.iter().filter_map(|v| of(v).number()).sum()))
        }
        "list.rows" => {
            let Val::Block(b) = &args[0] else { return Val::Missing };
            let columns: Vec<(&String, Rc<Vec<Val>>)> = b.iter().filter_map(|(k, v)| match v { Val::List(l) => Some((k, l.clone())), _ => None }).collect();
            let long = columns.iter().map(|c| c.1.len()).max().unwrap_or(0);
            if let Some((k, l)) = columns.iter().find(|c| c.1.len() != long) {
                return failed(format!("{k} has {} values, and another list has {long}", l.len()));
            }
            Val::List(Rc::new((0..long).map(|i| Val::Block(Rc::new(columns.iter().map(|(k, l)| ((*k).clone(), l[i].clone())).collect()))).collect()))
        }
        "logic.and" => Val::YesNo(yes(0) && yes(1)),
        "logic.or" => Val::YesNo(yes(0) || yes(1)),
        "logic.not" => Val::YesNo(!yes(0)),
        "logic.greater" => Val::YesNo(n(0) > n(1)),
        "logic.less" => Val::YesNo(n(0) < n(1)),
        "math.add" => args[0].with(n(0) + n(1)),
        "math.subtract" if matches!((&args[0], &args[1]), (Val::Time(_), Val::Time(_))) => Val::Duration(n(0) - n(1)),
        "math.subtract" => args[0].with(n(0) - n(1)),
        "math.multiply" => args[0].with(n(0) * n(1)),
        "math.divide" => args[0].with(n(0) / n(1)),
        "math.round" => {
            let by = 10f64.powi(n(1).clamp(0., 6.) as i32);
            args[0].with((n(0) * by).round() / by)
        }
        "text.contains" => Val::YesNo(text(0).to_lowercase().contains(&text(1).to_lowercase())),
        "text.number" => text(0).trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite()).map_or(Val::Missing, Val::Number),
        "text.split" if text(1).is_empty() => Val::List(Rc::new(vec![args[0].clone()])),
        "text.split" => Val::List(Rc::new(text(0).split(text(1)).map(|p| Val::text(p.trim())).filter(|p| p.is_there()).collect())),
        "time.now" => Val::Time(now),
        "time.after" => Val::Time(now + n(0)),
        "time.until" => Val::Duration(n(0) - now),
        "time.since" => Val::Duration(now - n(0)),
        "time.minutes" => Val::Duration(n(0) * 60.),
        "time.in-minutes" => Val::Number((n(0) / 60.).floor()),
        "time.today" => Val::Time(when::midnight(now as i64) as f64),
        "time.day" => Val::text(when::day(n(0) as i64)),
        other => failed(format!("{other} isn't known here")),
    }
}

/// Whether it gives something else as time goes.
pub fn is_clock(name: &str) -> bool {
    matches!(name, "time.now" | "time.until" | "time.since" | "time.today" | "time.after")
}
