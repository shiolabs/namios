use super::*;

/// A program as the checker gives it, by hand: only what these need.
fn program(data: Vec<Line>, view: Vec<Item>) -> Program {
    Program { every: 60, data, view, ..Default::default() }
}

fn line(name: &str, source: Source, shape: Shape) -> Line {
    Line { name: name.into(), source, shape }
}

fn call(f: &str, args: &[Expr], shape: Shape) -> Source {
    Source::Call(Call { function: f.into(), args: args.to_vec(), shape })
}

fn path(p: &str) -> Expr {
    Expr::Path(p.split('.').map(String::from).collect())
}

fn row(title: &str, value: Expr) -> Item {
    Item::Is(Box::new(Element { kind: "row".into(), title: Some(Expr::Text(vec![Part::Text(title.into())])), value: Some(value), ..Default::default() }))
}

fn none(v: Value) -> Value {
    panic!("asked for {v}")
}

#[test]
fn only_what_depends_on_a_change_is_computed_and_only_as_far_as_it_changes() {
    let url = Expr::Text(vec![Part::Text("https://a.example.com/".into()), Part::Path(vec!["have".into()])]);
    let data = vec![
        line("amount", Source::Plain(json!(100)), Shape::Number),
        line("have", Source::Plain(json!("E&R")), Shape::Text),
        line("rate", call("fetch.json", &[url], Shape::Number), Shape::Number),
        line("total", call("math.multiply", &[path("amount"), path("rate")], Shape::Number), Shape::Number),
    ];
    let mut field = Element { kind: "text-field".into(), title: Some(Expr::Text(vec![Part::Text("Amount".into())])), value: Some(path("amount")), sets: Some("amount".into()), ..Default::default() };
    let mut have = field.clone();
    (have.title, have.sets) = (Some(Expr::Text(vec![Part::Text("Have".into())])), Some("have".into()));
    let mut e = Engine::new(program(data, vec![Item::Is(Box::new(std::mem::take(&mut field))), Item::Is(Box::new(have)), row("Total", path("total"))]), &Value::Null, None);
    let mut asked = Vec::new();
    let mut ask = |v: Value| {
        asked.push(v["fetch"]["url"].as_str().unwrap().to_string());
        json!({ "status": 200, "body": "7.5" })
    };
    e.start(&mut ask).unwrap();
    assert_eq!(e.view().unwrap()[2]["value"], "750");
    e.event("Amount", &json!("200"), &mut ask).unwrap();
    assert_eq!(e.view().unwrap()[2]["value"], "1500");
    e.event("Amount", &json!("2x"), &mut ask).unwrap();
    assert_eq!(e.view().unwrap()[2]["value"], "1500", "not a number yet");
    e.event("Amount", &json!(""), &mut ask).unwrap();
    assert_eq!(e.view().unwrap()[2]["value"], "–");
    // An empty value in an address: it isn't sent.
    e.event("Have", &json!(""), &mut ask).unwrap();
    e.event("Have", &json!("a/b?c"), &mut ask).unwrap();
    assert_eq!(asked, ["https://a.example.com/E%26R", "https://a.example.com/a%2Fb%3Fc"]);
}

#[test]
fn a_failure_is_shown_where_its_needed_and_can_be_asked_again() {
    let section = |title: &str, value: &str| Item::Is(Box::new(Element { kind: "section".into(), title: Some(Expr::Text(vec![Part::Text(title.into())])), items: vec![row("Value", path(value))], ..Default::default() }));
    let data = vec![
        line("a", call("fetch.json", &[Expr::Text(vec![Part::Text("https://a.example.com/".into())])], Shape::Number), Shape::Number),
        line("b", call("math.add", &[path("a"), Expr::Number(1.)], Shape::Number), Shape::Number),
        line("c", Source::Plain(json!(5)), Shape::Number),
    ];
    let mut e = Engine::new(program(data, vec![section("One", "b"), section("Two", "c")]), &Value::Null, None);
    let mut works = false;
    let mut ask = |_| if std::mem::replace(&mut works, true) { json!({ "body": "1" }) } else { json!({ "problem": "a.example.com can't be reached." }) };
    e.start(&mut ask).unwrap();
    let v = e.view().unwrap();
    assert_eq!(v[0]["items"], json!([{ "is": "text", "text": "a.example.com can't be reached." }, { "is": "button", "label": "Try Again", "id": "One > Try Again" }]));
    assert_eq!(v[1]["items"][0]["value"], "5");
    e.event("One > Try Again", &Value::Null, &mut ask).unwrap();
    assert_eq!(e.view().unwrap()[0]["items"][0]["value"], "2");
}

#[test]
fn steps_read_what_was_and_a_function_reads_its_package_again() {
    let set = |a: &str, b: &str| Step::Set(a.into(), Source::Value(path(b)));
    let button = |label: &str, steps| Item::Is(Box::new(Element { kind: "button".into(), title: Some(Expr::Text(vec![Part::Text(label.into())])), steps: Some(steps), ..Default::default() }));
    let on = Step::Call(Call { function: "net.on".into(), args: vec![path("a")], shape: Shape::Nothing });
    let data = vec![line("a", Source::Plain(json!("1")), Shape::Text), line("b", Source::Plain(json!("2")), Shape::Text), line("n", call("net.all", &[], Shape::List(Box::new(Shape::Text))), Shape::List(Box::new(Shape::Text)))];
    let mut e = Engine::new(program(data, vec![button("Swap", vec![set("a", "b"), set("b", "a")]), button("On", vec![on, set("a", "b")]), row("A", path("a"))]), &Value::Null, None);
    let mut asked = Vec::new();
    let mut ask = |v: Value| {
        asked.push(v["command"]["function"].as_str().unwrap().to_string());
        let on = v["command"]["function"] == "net.on";
        json!({ "code": if on { 4 } else { 0 }, "out": "x\ny\n", "err": "Error: not authorized\n" })
    };
    e.start(&mut ask).unwrap();
    e.view().unwrap();
    e.event("Swap", &Value::Null, &mut ask).unwrap();
    assert_eq!(e.state().unwrap(), json!({ "a": "2", "b": "1" }));
    // It failed: what comes after isn't done, and why is shown.
    e.event("On", &Value::Null, &mut ask).unwrap();
    assert_eq!(e.state().unwrap()["a"], "2");
    assert_eq!(e.view().unwrap()[0]["text"], "Error: not authorized");
    assert_eq!(asked, ["net.all", "net.on", "net.all"]);
}

#[test]
fn new_values_from_outside_change_the_state_alone() {
    let data = vec![
        line("percent", Source::Plain(json!(0)), Shape::Number),
        line("left", call("math.subtract", &[Expr::Number(100.), path("percent")], Shape::Number), Shape::Number),
    ];
    let mut e = Engine::new(program(data, vec![row("Left", path("left"))]), &Value::Null, None);
    e.start(&mut none).unwrap();
    e.set(&json!({ "percent": 40, "left": 1, "other": true }), &mut none).unwrap();
    assert_eq!(e.view().unwrap()[0]["value"], "60");
}

#[test]
fn a_time_that_has_come() {
    let data = vec![line("ends", Source::Plain(Value::Null), Shape::Time), line("n", Source::Plain(json!(0)), Shape::Number)];
    let mut p = program(data, Vec::new());
    p.at = vec![("ends".into(), vec![Step::Set("n".into(), call("math.add", &[path("n"), Expr::Number(1.)], Shape::Number))])];
    let mut e = Engine::new(p, &json!({ "ends": 5, "n": 2 }), None);
    e.start(&mut none).unwrap();
    assert_eq!((e.state().unwrap(), e.next()), (json!({ "ends": null, "n": 3 }), None));
}

#[test]
fn a_view_that_goes_on_is_stopped() {
    let items = |n: usize| Expr::Path(vec!["l".into()]) == path("l") && n > 0;
    assert!(items(1));
    let mut view = Vec::new();
    for i in 0..4 {
        view = vec![Item::For { name: format!("x{i}"), list: vec!["l".into()], data: Vec::new(), items: view, empty: None }];
    }
    let l: Vec<i32> = (0..100).collect();
    let mut e = Engine::new(program(vec![line("l", Source::Plain(json!(l)), Shape::List(Box::new(Shape::Number)))], view), &Value::Null, None);
    assert!(e.view().unwrap_err().contains("more than 10000 items"));
}

#[test]
fn what_is_printed_and_answered_is_read_by_its_shape() {
    use crate::program::Field;
    let f = |name: &str, shape, optional| Field { name: name.into(), shape, optional };
    let shape = Shape::List(Box::new(Shape::Record(vec![f("name", Shape::Text, false), f("on", Shape::YesNo, false), f("size", Shape::Bytes, true)])));
    let v = value::printed("Home\ttrue\t12\nCafé: a b\tno\t\n", &shape).unwrap();
    assert_eq!(v.json(), json!([{ "name": "Home", "on": true, "size": 12 }, { "name": "Café: a b", "on": false, "size": null }]));
    assert!(value::printed("Home\ttrue\n", &shape).unwrap_err().contains("line 1 has 2 values with tabs between, not the 3"));
    assert_eq!(value::printed("", &shape).unwrap(), Val::List(Rc::default()));
    let said = value::read(&json!([{ "name": "a", "on": 5 }]), &shape, "").unwrap_err();
    assert_eq!(said, "[0].on is 5, not a yes-no");
    assert!(value::read(&json!([{ "name": "a" }]), &shape, "").unwrap_err().contains("[0] has no on: say optional"));
}

#[test]
fn std_on_lists() {
    let l = |v: Value| plain(&v);
    let items = l(json!([{ "n": "b", "v": 2 }, { "n": "a", "v": 3 }, { "n": "c" }]));
    let run = |name: &str, args: &[Val], fields: &[&str]| functions::call(name, args, fields, 1000.).json();
    let m = Val::Missing;
    assert_eq!(run("list.sort", &[items.clone(), m.clone()], &["", "v"]), json!([{ "n": "b", "v": 2 }, { "n": "a", "v": 3 }]));
    assert_eq!(run("list.sort-down", &[items.clone(), m.clone()], &["", "n"])[0]["n"], "c");
    assert_eq!(run("list.sum", &[items.clone(), m.clone()], &["", "v"]), 5);
    let abc = l(json!(["a", "b", "c"]));
    let word = |t: &str| Val::text(t);
    assert_eq!(run("list.move", &[abc.clone(), word("a"), word("c")], &["", "", ""]), json!(["b", "c", "a"]));
    assert_eq!(run("list.move", &[abc.clone(), word("c"), word("a")], &["", "", ""]), json!(["c", "a", "b"]));
    assert_eq!(run("list.move", &[abc, word("x"), word("a")], &["", "", ""]), json!(["a", "b", "c"]));
    let two = l(json!([{ "n": "a" }, { "n": "b" }, { "n": "c" }]));
    assert_eq!(run("list.order", &[two.clone(), m.clone(), l(json!(["c", "a"]))], &["", "n", ""]), json!([{ "n": "c" }, { "n": "a" }, { "n": "b" }]));
    assert_eq!(run("list.field", &[two, m.clone()], &["", "n"]), json!(["a", "b", "c"]));
    assert_eq!(run("list.from", &[items.clone(), m.clone(), Val::Number(3.)], &["", "v", ""]), json!([{ "n": "a", "v": 3 }]));
    assert_eq!(run("list.item", &[items.clone(), Val::Number(9.)], &["", ""]), Value::Null);
    assert_eq!(run("map.get", &[l(json!({ "3": "Cloudy" })), Val::Number(3.)], &["", ""]), "Cloudy");
    assert_eq!(run("list.rows", &[l(json!({ "a": [1, 2], "b": [3, 4] }))], &[""]), json!([{ "a": 1, "b": 3 }, { "a": 2, "b": 4 }]));
    assert_eq!(run("math.divide", &[Val::Number(1.), Val::Number(0.)], &["", ""]), Value::Null);
    assert!(crate::program::STD.iter().filter(|s| !is_outside(s.name) && s.gives != crate::program::Gives::Done).all(|s| {
        let args = vec![Val::Number(1.); s.takes.len()];
        !matches!(functions::call(s.name, &args, &vec![""; s.takes.len()], 0.), Val::Failed(why) if why.contains("isn't known"))
    }));
}

#[test]
fn the_island_is_over_when_nothing_is_in_it_and_its_button_does_its_steps() {
    let text = |t: &str| Expr::Text(vec![Part::Text(t.into())]);
    let steps = vec![Step::Set("on".into(), Source::Plain(json!(false)))];
    let mut p = program(vec![line("on", Source::Plain(json!(true)), Shape::YesNo), line("since", Source::Plain(json!(100)), Shape::Time)], Vec::new());
    p.island = vec![BarItem::If {
        when: vec!["on".into()],
        then: vec![BarItem::Icon("mic".into()), BarItem::Text(text("Listening")), BarItem::Elapsed(vec!["since".into()]), BarItem::Click(steps.clone()), BarItem::Button { title: text("Cancel"), icon: "stop".into(), steps }],
        other: Vec::new(),
    }];
    let mut e = Engine::new(p, &json!({ "on": true, "since": 100 }), None);
    e.start(&mut none).unwrap();
    assert_eq!(e.island(), json!({ "icon": "mic", "text": "Listening", "elapsed_from": 100, "click": "click", "buttons": [{ "id": "Cancel", "title": "Cancel", "icon": "stop" }] }));
    e.event("Cancel", &Value::Null, &mut none).unwrap();
    assert_eq!(e.island(), Value::Null);
}

#[test]
fn what_is_typed_is_in_the_launchers_rows_and_a_press_copies_it() {
    let text = |t: &str| Expr::Text(vec![Part::Text(t.into())]);
    let mut p = program(vec![line("phrase", Source::Plain(json!("")), Shape::Text)], vec![row("A", path("phrase"))]);
    p.query = "phrase".into();
    let mut e = Engine::new(p, &Value::Null, None);
    e.start(&mut none).unwrap();
    assert!(!e.view().unwrap().to_string().contains("smi"));
    e.typed("smi", &mut none).unwrap();
    assert!(e.view().unwrap().to_string().contains("smi"));
    let steps = ["clipboard.copy", "link.open"].map(|f| Step::Call(crate::program::Call { function: f.into(), args: vec![text("https://a.example")], shape: Shape::Nothing }));
    e.act(Vec::new(), &steps, Own::default(), &mut none).unwrap();
    assert_eq!(e.outs(), [json!({ "copy": "https://a.example" }), json!({ "open": "https://a.example" })]);
    assert!(e.outs().is_empty());
}

#[test]
fn a_press_on_the_bar_does_its_steps_while_it_runs() {
    let mut p = program(vec![line("said", Source::Plain(json!("a")), Shape::Text)], vec![]);
    p.bar = vec![BarItem::Text(path("said")), BarItem::Click(vec![Step::Set("said".into(), Source::Plain(json!("b")))])];
    let mut e = Engine::new(p, &Value::Null, None);
    e.start(&mut none).unwrap();
    // A single run says no press: nothing would be there to take it.
    assert!(e.bar(false).unwrap().get("click").is_none());
    let bar = e.bar(true).unwrap();
    e.event(bar["click"].as_str().unwrap(), &json!(true), &mut none).unwrap();
    assert_eq!((&bar["text"], &e.bar(true).unwrap()["text"]), (&json!("a"), &json!("b")));
}

#[test]
fn what_is_told_everything_wakes_for_nothing() {
    let watch = |watch| crate::program::Function { watch, ..Default::default() };
    let with = |lines: Vec<Line>, watches| {
        let mut p = program(lines, vec![]);
        p.functions.insert("a.now".into(), watch(watches));
        let mut e = Engine::new(p, &Value::Null, None);
        e.start(&mut |_| json!({ "code": 0, "out": "1", "err": "" })).unwrap();
        e
    };
    let asks = || line("n", call("a.now", &[], Shape::Number), Shape::Number);
    assert!(with(vec![asks()], true).is_told());
    assert!(!with(vec![asks()], false).is_told());
    assert!(!with(vec![asks(), line("t", call("time.now", &[], Shape::Time), Shape::Time)], true).is_told());
}

#[test]
fn a_progress_of_bytes_has_its_most_in_bytes() {
    let data = vec![
        line("done", call("x.done", &[], Shape::Bytes), Shape::Bytes),
        line("size", call("x.size", &[], Shape::Bytes), Shape::Bytes),
    ];
    let bar = Element { kind: "progress".into(), value: Some(path("done")), fields: [("max".to_string(), path("size"))].into_iter().collect(), ..Default::default() };
    let mut e = Engine::new(program(data, vec![Item::Is(Box::new(bar))]), &Value::Null, None);
    e.start(&mut |v| json!({ "code": 0, "out": if v.to_string().contains("x.done") { "300" } else { "700" }, "err": "" })).unwrap();
    let shown = e.view().unwrap();
    assert_eq!((&shown[0]["value"], &shown[0]["max"]), (&json!(300.), &json!(700.)), "{shown}");
}

/// A picture's address is a line in data: nothing is asked for it here, and none is shown while
/// something in it is missing.
#[test]
fn a_picture_in_data() {
    let url = |p: &str| Expr::Text(vec![Part::Text("https://a.example.com/".into()), Part::Path(vec![p.into()]), Part::Text(".jpg".into())]);
    let show = |n: &str| Item::Is(Box::new(Element { kind: "image.show".into(), title: Some(Expr::Path(vec![n.into()])), ..Default::default() }));
    let data = vec![
        line("id", Source::Plain(json!("a b")), Shape::Text),
        line("empty", Source::Plain(json!("")), Shape::Text),
        line("cover", call("fetch.image", &[url("id")], Shape::Image), Shape::Image),
        line("no", call("fetch.image", &[url("empty")], Shape::Image), Shape::Image),
    ];
    let mut e = Engine::new(program(data, vec![show("cover"), show("no")]), &Value::Null, None);
    e.start(&mut |v| panic!("asked for {v}")).unwrap();
    let v = e.view().unwrap();
    assert_eq!((v.as_array().unwrap().len(), v[0]["from"].as_str()), (1, Some("https://a.example.com/a%20b.jpg")), "{v}");
}

/// No battery, nothing playing: not there, and no failure. Every example reads as its shape.
#[test]
fn what_the_desktop_hasnt_now_is_missing() {
    let data = vec![line("level", call("battery.level", &[], Shape::Number), Shape::Number)];
    let mut e = Engine::new(program(data, vec![row("Charge", path("level"))]), &Value::Null, None);
    e.start(&mut |_| json!({ "code": 0, "none": true })).unwrap();
    assert_eq!(e.view().unwrap()[0]["value"], "–");
    assert!(!e.troubled());
    for d in crate::program::DESKTOP {
        if let Some(of) = d.gives {
            let read = value::printed(d.example, &of());
            assert!(read.is_ok(), "{}: {read:?}", d.name);
        }
    }
}

/// A shape that moves is known by its item's id wherever it is in the list; a field in an if is
/// over the one before it.
#[test]
fn a_shape_that_moves_has_a_key_and_fields_in_an_if() {
    let fields = |f: &[(&str, Expr)]| f.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<BTreeMap<_, _>>();
    let text = |t: &str| Expr::Text(vec![Part::Text(t.into())]);
    let shape = Element { kind: "shape.box".into(), fields: fields(&[("motion.change", text("smooth")), ("width", Expr::Number(4.))]), whens: vec![crate::program::When { when: vec!["d".into(), "on".into()], then: fields(&[("width", Expr::Number(9.))]), other: BTreeMap::new() }], ..Default::default() };
    let of = |all: Value| {
        let data = vec![line("all", Source::Plain(all), Shape::Any)];
        let mut e = Engine::new(program(data, vec![Item::For { name: "d".into(), list: vec!["all".into()], data: vec![], items: vec![Item::Is(Box::new(shape.clone()))], empty: None }]), &Value::Null, None);
        e.start(&mut none).unwrap();
        let v = e.view().unwrap();
        v.as_array().unwrap().iter().map(|s| (s["key"].as_str().unwrap().to_string(), s["look"]["width"].as_f64().unwrap())).collect::<Vec<_>>()
    };
    let one = of(json!([{ "id": "a", "on": true }, { "id": "b", "on": false }]));
    let two = of(json!([{ "id": "b", "on": false }, { "id": "a", "on": true }]));
    assert_eq!((one[0].1, one[1].1), (9., 4.));
    assert_eq!((&one[0], &one[1]), (&two[1], &two[0]));
}
