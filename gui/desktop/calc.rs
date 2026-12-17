//! Launcher calculator: arithmetic, percentages and unit conversions.

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn skip(&mut self) {
        while self.text.get(self.at).is_some_and(|c| *c == b' ') {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.skip();
        let there = self.text.get(self.at) == Some(&c);
        if there {
            self.at += 1;
        }
        there
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        loop {
            if self.eat(b'+') {
                value += self.product()?;
            } else if self.eat(b'-') {
                value -= self.product()?;
            } else {
                return Some(value);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        loop {
            if self.eat(b'*') {
                value *= self.power()?;
            } else if self.eat(b'/') {
                value /= self.power()?;
            } else if self.eat(b'%') {
                value %= self.power()?;
            } else {
                return Some(value);
            }
        }
    }

    /// Right-associative: 2^3^2 is 2^9.
    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.eat(b'^') { Some(base.powf(self.power()?)) } else { Some(base) }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat(b'-') {
            return Some(-self.power()?);
        }
        if self.eat(b'+') {
            return self.power();
        }
        self.atom()
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(b'(') {
            let value = self.sum()?;
            return self.eat(b')').then_some(value);
        }
        self.skip();
        let rest = self.text.get(self.at..)?;
        if rest.starts_with(b"sqrt") {
            self.at += 4;
            if !self.eat(b'(') {
                return None;
            }
            let value = self.sum()?;
            return self.eat(b')').then_some(value.sqrt());
        }
        if rest.starts_with(b"0x") {
            let digits = rest[2..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
            let value = u64::from_str_radix(std::str::from_utf8(&rest[2..2 + digits]).ok()?, 16).ok()?;
            self.at += 2 + digits;
            return Some(value as f64);
        }
        let digits = rest.iter().take_while(|c| c.is_ascii_digit() || **c == b'.' || **c == b',').count();
        let number = number_of(std::str::from_utf8(&rest[..digits]).ok()?);
        self.at += digits;
        number
    }
}

/// "1,000" and "1.000.000" group thousands (a separator then exactly three digits, each time);
/// otherwise a single `,` or `.` is the decimal point ("1,5", "2.75"). With both, the last is.
fn number_of(text: &str) -> Option<f64> {
    let thousands_by = |sep: char| {
        let mut groups = text.split(sep);
        let first = groups.next().unwrap_or("");
        let rest: Vec<&str> = groups.collect();
        !rest.is_empty() && (1..=3).contains(&first.len()) && first.bytes().all(|c| c.is_ascii_digit()) && rest.iter().all(|g| g.len() == 3 && g.bytes().all(|c| c.is_ascii_digit()))
    };
    let plain = match (text.rfind(','), text.rfind('.')) {
        (Some(c), Some(d)) if c > d => text.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => text.replace(',', ""),
        (Some(_), None) if thousands_by(',') => text.replace(',', ""),
        (Some(_), None) => text.replace(',', "."),
        (None, Some(_)) if text.matches('.').count() > 1 && thousands_by('.') => text.replace('.', ""),
        _ => text.to_string(),
    };
    plain.parse().ok()
}

/// The note is the hex of a whole number or what was converted.
pub fn work_out(text: &str) -> Option<(String, Option<String>)> {
    let text = text.trim();
    if let Some(found) = convert(text).or_else(|| percent_of(text)) {
        return Some(found);
    }
    // Needs an operator; a bare number or word is not a sum.
    let does_something = text.contains(['+', '*', '/', '%', '^', '(']) || text.get(1..).is_some_and(|t| t.contains('-'));
    if !does_something || !text.starts_with(|c: char| c.is_ascii_digit() || "(-+.s".contains(c)) {
        return None;
    }
    let mut parser = Parser { text: text.as_bytes(), at: 0 };
    let value = parser.sum()?;
    parser.skip();
    if parser.at != text.len() || !value.is_finite() {
        return None;
    }
    // Hex alongside only for hex asked.
    let (answer, hex) = written(value);
    Some((answer, hex.filter(|_| text.to_ascii_lowercase().contains("0x"))))
}

fn written(value: f64) -> (String, Option<String>) {
    if value.fract() == 0. && value.abs() < 9e15 {
        let whole = value as i64;
        let digits = whole.unsigned_abs().to_string();
        let mut grouped = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        let sign = if whole < 0 { "-" } else { "" };
        return (format!("{sign}{grouped}"), (whole > 9).then(|| format!("0x{whole:X}")));
    }
    let text = format!("{value:.10}");
    (text.trim_end_matches('0').trim_end_matches('.').to_string(), None)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Length,
    Mass,
    Volume,
    Temperature,
    Data,
    Time,
    Speed,
}

/// `base`: how many of the kind's base unit one of it is. `asked_only`: matched only after "to"/"in".
struct Unit {
    names: &'static [&'static str],
    kind: Kind,
    base: f64,
    short: &'static str,
    long: &'static str,
    other: &'static str,
    asked_only: bool,
}

const fn u(names: &'static [&'static str], kind: Kind, base: f64, short: &'static str, long: &'static str, other: &'static str) -> Unit {
    Unit { names, kind, base, short, long, other, asked_only: false }
}

const fn asked(unit: Unit) -> Unit {
    Unit { asked_only: true, ..unit }
}

use Kind::*;

const UNITS: &[Unit] = &[
    u(&["mm", "millimetre", "millimetres", "millimeter", "millimeters"], Length, 0.001, "mm", "millimetres", "in"),
    u(&["cm", "centimetre", "centimetres", "centimeter", "centimeters"], Length, 0.01, "cm", "centimetres", "in"),
    u(&["m", "metre", "metres", "meter", "meters"], Length, 1., "m", "metres", "ft"),
    u(&["km", "kilometre", "kilometres", "kilometer", "kilometers"], Length, 1000., "km", "kilometres", "mi"),
    u(&["in", "inch", "inches", "\""], Length, 0.0254, "in", "inches", "cm"),
    u(&["ft", "foot", "feet", "'"], Length, 0.3048, "ft", "feet", "m"),
    u(&["yd", "yard", "yards"], Length, 0.9144, "yd", "yards", "m"),
    u(&["mi", "mile", "miles"], Length, 1609.344, "mi", "miles", "km"),
    u(&["mg", "milligram", "milligrams"], Mass, 1e-6, "mg", "milligrams", "g"),
    u(&["g", "gram", "grams"], Mass, 0.001, "g", "grams", "oz"),
    u(&["kg", "kilo", "kilos", "kilogram", "kilograms"], Mass, 1., "kg", "kilograms", "lb"),
    asked(u(&["t", "tonne", "tonnes"], Mass, 1000., "t", "tonnes", "lb")),
    u(&["oz", "ounce", "ounces"], Mass, 0.028349523125, "oz", "ounces", "g"),
    u(&["lb", "lbs", "pound", "pounds"], Mass, 0.45359237, "lb", "pounds", "kg"),
    u(&["st", "stone", "stones"], Mass, 6.35029318, "st", "stone", "kg"),
    u(&["ml", "millilitre", "millilitres", "milliliter", "milliliters"], Volume, 0.001, "ml", "millilitres", "fl oz"),
    u(&["cl", "centilitre", "centilitres", "centiliter", "centiliters"], Volume, 0.01, "cl", "centilitres", "fl oz"),
    u(&["dl", "decilitre", "decilitres", "deciliter", "deciliters"], Volume, 0.1, "dl", "decilitres", "cups"),
    u(&["l", "litre", "litres", "liter", "liters"], Volume, 1., "l", "litres", "gal"),
    u(&["tsp", "teaspoon", "teaspoons"], Volume, 0.00492892159375, "tsp", "teaspoons", "ml"),
    u(&["tbsp", "tablespoon", "tablespoons"], Volume, 0.01478676478125, "tbsp", "tablespoons", "ml"),
    u(&["fl oz", "floz", "fluid ounce", "fluid ounces"], Volume, 0.0295735295625, "fl oz", "fluid ounces", "ml"),
    u(&["cup", "cups"], Volume, 0.2365882365, "cups", "cups", "ml"),
    u(&["pt", "pint", "pints"], Volume, 0.473176473, "pt", "pints", "l"),
    u(&["qt", "quart", "quarts"], Volume, 0.946352946, "qt", "quarts", "l"),
    u(&["gal", "gallon", "gallons"], Volume, 3.785411784, "gal", "gallons", "l"),
    u(&["°c", "c", "celsius", "degc"], Temperature, 0., "°C", "degrees Celsius", "°f"),
    u(&["°f", "f", "fahrenheit", "degf"], Temperature, 0., "°F", "degrees Fahrenheit", "°c"),
    asked(u(&["k", "kelvin", "kelvins"], Temperature, 0., "K", "kelvin", "°c")),
    asked(u(&["b", "byte", "bytes"], Data, 1., "B", "bytes", "kb")),
    u(&["kb", "kilobyte", "kilobytes"], Data, 1e3, "kB", "kilobytes", "kib"),
    u(&["mb", "megabyte", "megabytes"], Data, 1e6, "MB", "megabytes", "mib"),
    u(&["gb", "gigabyte", "gigabytes"], Data, 1e9, "GB", "gigabytes", "gib"),
    u(&["tb", "terabyte", "terabytes"], Data, 1e12, "TB", "terabytes", "tib"),
    u(&["kib", "kibibyte", "kibibytes"], Data, 1024., "KiB", "kibibytes", "kb"),
    u(&["mib", "mebibyte", "mebibytes"], Data, 1048576., "MiB", "mebibytes", "mb"),
    u(&["gib", "gibibyte", "gibibytes"], Data, 1073741824., "GiB", "gibibytes", "gb"),
    u(&["tib", "tebibyte", "tebibytes"], Data, 1099511627776., "TiB", "tebibytes", "tb"),
    u(&["ms", "millisecond", "milliseconds"], Time, 0.001, "ms", "milliseconds", "s"),
    asked(u(&["s", "sec", "secs", "second", "seconds"], Time, 1., "s", "seconds", "min")),
    u(&["min", "mins", "minute", "minutes"], Time, 60., "min", "minutes", "h"),
    u(&["h", "hr", "hrs", "hour", "hours"], Time, 3600., "h", "hours", "min"),
    u(&["day", "days"], Time, 86400., "days", "days", "h"),
    u(&["week", "weeks"], Time, 604800., "weeks", "weeks", "days"),
    u(&["km/h", "kmh", "kph"], Speed, 1. / 3.6, "km/h", "kilometres an hour", "mph"),
    u(&["mph"], Speed, 0.44704, "mph", "miles an hour", "km/h"),
    u(&["m/s"], Speed, 1., "m/s", "metres a second", "km/h"),
    u(&["kn", "knot", "knots"], Speed, 0.514444, "kn", "knots", "km/h"),
];

fn unit(name: &str) -> Option<&'static Unit> {
    let name = name.trim();
    UNITS.iter().find(|u| u.names.contains(&name))
}

fn kelvin(value: f64, unit: &Unit) -> f64 {
    match unit.short {
        "°C" => value + 273.15,
        "°F" => (value - 32.) * 5. / 9. + 273.15,
        _ => value,
    }
}

fn from_kelvin(value: f64, unit: &Unit) -> f64 {
    match unit.short {
        "°C" => value - 273.15,
        "°F" => (value - 273.15) * 9. / 5. + 32.,
        _ => value,
    }
}

/// Accepts `.` or `,` as decimal point; returns the number and the rest.
fn number_first(text: &str) -> Option<(f64, &str)> {
    let minus = text.starts_with('-');
    let digits = text[minus as usize..].bytes().take_while(|c| c.is_ascii_digit() || *c == b'.' || *c == b',').count();
    if digits == 0 {
        return None;
    }
    let end = minus as usize + digits;
    let value: f64 = number_of(&text[minus as usize..end])? * if minus { -1. } else { 1. };
    Some((value, &text[end..]))
}

/// At most six significant figures, no trailing zeros, thousands separators.
fn amount(value: f64) -> String {
    let figures = if value == 0. { 0 } else { (5 - value.abs().log10().floor() as i32).clamp(0, 10) as usize };
    let text = format!("{value:.figures$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text };
    let (sign, text) = text.strip_prefix('-').map_or(("", text.as_str()), |t| ("-", t));
    let (whole, part) = text.split_once('.').map_or((text, None), |(w, p)| (w, Some(p)));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let shown = match part {
        Some(p) => format!("{grouped}.{p}"),
        None => grouped,
    };
    if shown == "0" || shown.is_empty() { "0".into() } else { format!("{sign}{shown}") }
}

/// Without a target unit, converts to the unit's `other`.
fn convert(text: &str) -> Option<(String, Option<String>)> {
    let (_, from, result, to) = measure(text)?;
    let mut about = format!("{} to {}", from.long, to.long);
    about[..1].make_ascii_uppercase();
    Some((format!("{} {}", amount(result), to.short), Some(about)))
}

/// For a whole-number sum, `answer_in` holds the hexadecimal.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub asked: String,
    pub asked_in: Option<String>,
    pub answer: String,
    pub answer_in: Option<String>,
}

pub fn card(text: &str) -> Option<Card> {
    let text = text.trim();
    let named = |unit: &Unit| {
        let mut long = unit.long.to_string();
        long[..1].make_ascii_uppercase();
        long
    };
    if let Some((value, from, result, to)) = measure(text) {
        return Some(Card { asked: format!("{} {}", amount(value), from.short), asked_in: Some(named(from)), answer: format!("{} {}", amount(result), to.short), answer_in: Some(named(to)) });
    }
    let (answer, about) = work_out(text)?;
    if percent_of(text).is_some() {
        return Some(Card { asked: about.unwrap_or_else(|| text.to_string()), asked_in: None, answer, answer_in: None });
    }
    let asked: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '*' => " × ".to_string(),
            '/' => " ÷ ".to_string(),
            '+' | '^' => format!(" {c} "),
            c => c.to_string(),
        })
        .collect();
    Some(Card { asked: asked.trim().to_string(), asked_in: None, answer, answer_in: about })
}

fn measure(text: &str) -> Option<(f64, &'static Unit, f64, &'static Unit)> {
    let lower = text.to_lowercase();
    let (value, rest) = number_first(lower.trim())?;
    let rest = rest.trim();
    // Splits on the last separator ("5 in in cm").
    let split = [" in ", " to ", " as ", " = ", "="].iter().filter_map(|w| rest.rfind(w).map(|at| (at, w.len()))).max();
    let (from, to) = match split {
        Some((at, long)) => (unit(&rest[..at])?, Some(unit(&rest[at + long..])?)),
        None => (unit(rest)?, None),
    };
    if to.is_none() && from.asked_only {
        return None;
    }
    let to = match to {
        Some(to) => to,
        None => unit(from.other)?,
    };
    if from.kind != to.kind || std::ptr::eq(from, to) {
        return None;
    }
    let result = if from.kind == Temperature { from_kelvin(kelvin(value, from), to) } else { value * from.base / to.base };
    result.is_finite().then_some((value, from, result, to))
}

fn percent_of(text: &str) -> Option<(String, Option<String>)> {
    let (part, rest) = number_first(text)?;
    let rest = rest.trim_start().strip_prefix('%')?.trim_start().strip_prefix("of")?;
    let (whole, rest) = number_first(rest.trim_start())?;
    if !rest.trim().is_empty() {
        return None;
    }
    Some((amount(part / 100. * whole), Some(format!("{}% of {}", amount(part), amount(whole)))))
}

#[cfg(test)]
mod tests {
    use super::{Card, card, work_out};

    #[test]
    fn an_answer_as_its_card_says_it() {
        let card_of = |t: &str| card(t).map(|c| (c.asked, c.asked_in.unwrap_or_default(), c.answer, c.answer_in.unwrap_or_default()));
        assert_eq!(card_of("5 km in miles"), Some(("5 km".into(), "Kilometres".into(), "3.10686 mi".into(), "Miles".into())));
        assert_eq!(card_of("72f"), Some(("72 °F".into(), "Degrees Fahrenheit".into(), "22.2222 °C".into(), "Degrees Celsius".into())));
        assert_eq!(card_of("23*19"), Some(("23 × 19".into(), String::new(), "437".into(), String::new())));
        assert_eq!(card_of("15% of 80"), Some(("15% of 80".into(), String::new(), "12".into(), String::new())));
        assert_eq!(card("2 + 2"), Some(Card { asked: "2 + 2".into(), asked_in: None, answer: "4".into(), answer_in: None }));
        for t in ["5 km in miles", "23*19", "15% of 80", "1/3"] {
            assert_eq!(card(t).map(|c| c.answer), work_out(t).map(|w| w.0), "{t}");
        }
        assert_eq!(card("firefox"), None);
    }

    #[test]
    fn measures_in_others() {
        let said = |t: &str| work_out(t).map(|r| (r.0, r.1.unwrap_or_default()));
        assert_eq!(said("5 km in miles"), Some(("3.10686 mi".into(), "Kilometres to miles".into())));
        assert_eq!(said("10 km"), Some(("6.21371 mi".into(), "Kilometres to miles".into())));
        assert_eq!(said("72f").map(|r| r.0), Some("22.2222 °C".into()));
        assert_eq!(said("100 °C to F").map(|r| r.0), Some("212 °F".into()));
        assert_eq!(said("-40 c").map(|r| r.0), Some("-40 °F".into()));
        assert_eq!(said("3 cups to ml").map(|r| r.0), Some("709.765 ml".into()));
        assert_eq!(said("1 GB in MiB").map(|r| r.0), Some("953.674 MiB".into()));
        assert_eq!(said("90 min in hours").map(|r| r.0), Some("1.5 h".into()));
        assert_eq!(said("2,5 kg").map(|r| r.0), Some("5.51156 lb".into()));
        assert_eq!(said("1 mi in ft").map(|r| r.0), Some("5,280 ft".into()));
        assert_eq!(said("100 km/h").map(|r| r.0), Some("62.1371 mph".into()));
        assert_eq!(said("300 k in c").map(|r| r.0), Some("26.85 °C".into()));
        assert_eq!(said("15% of 80"), Some(("12".into(), "15% of 80".into())));
        for text in ["4k", "4k video", "7 days to die", "5 km in kg", "3 s", "2 t", "1password", "5 km in km"] {
            assert_eq!(work_out(text), None, "{text}");
        }
    }

    fn shown(text: &str) -> Option<String> {
        work_out(text).map(|r| r.0)
    }

    #[test]
    fn sums() {
        assert_eq!(work_out("2^10 * 3"), Some(("3,072".into(), None)));
        assert_eq!(work_out("0x10 + 1"), Some(("17".into(), Some("0x11".into()))));
        assert_eq!(shown("1,000+1"), Some("1,001".into()));
        assert_eq!(shown("1.000.000/4"), Some("250,000".into()));
        assert_eq!(shown("1,234.5*2"), Some("2,469".into()));
        assert_eq!(shown("1.234,5*2"), Some("2,469".into()));
        assert_eq!(shown("2.5+1,25"), Some("3.75".into()));
        assert_eq!(shown("1,5+1"), Some("2.5".into()));
        assert_eq!(shown("1 + 2 * 3"), Some("7".into()));
        assert_eq!(shown("(1 + 2) * 3"), Some("9".into()));
        assert_eq!(shown("2^3^2"), Some("512".into()));
        assert_eq!(shown("-2^2"), Some("-4".into()));
        assert_eq!(shown("10 % 3"), Some("1".into()));
        assert_eq!(shown("1/4"), Some("0.25".into()));
        assert_eq!(shown("1,5*2"), Some("3".into()));
        assert_eq!(shown("0x10 + 1"), Some("17".into()));
        assert_eq!(shown("sqrt(81)"), Some("9".into()));
    }

    #[test]
    fn not_sums() {
        for text in ["", "7", "firefox", "2 +", "1/0", "(1", "system-settings", "4k video", "s"] {
            assert_eq!(shown(text), None, "{text}");
        }
    }
}
