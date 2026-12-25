use serde_json::{json, Value};

use super::*;

/// The messages of a call that makes surface "s" of `components`, with
/// `sendDataModel` if it `sends_data`.
fn made(components: &Value, sends_data: bool) -> Vec<Value> {
    let create = json!({"version": "1.0", "createSurface": {"surfaceId": "s",
        "catalogId": a2ui::Catalog::basic().id(), "sendDataModel": sends_data}});
    let mut messages = vec![create];
    messages.extend(changed(components));
    messages
}

/// The messages of a call that makes surface "s" in place of the one there.
fn made_again(components: &Value) -> Vec<Value> {
    let mut messages = vec![json!({"version": "1.0", "deleteSurface": {"surfaceId": "s"}})];
    messages.extend(made(components, false));
    messages
}

fn changed(components: &Value) -> Vec<Value> {
    vec![json!({"version": "1.0", "updateComponents":
            {"surfaceId": "s", "components": components}})]
}

/// The messages of a call that writes `value` at `path`.
fn wrote(path: &str, value: &Value) -> Vec<Value> {
    vec![json!({"version": "1.0", "updateDataModel":
        {"surfaceId": "s", "path": path, "value": value}})]
}

fn column(id: &str, children: &[&str]) -> Value {
    json!({"id": id, "component": "Column", "children": children})
}

fn text(id: &str, text: &str) -> Value {
    json!({"id": id, "component": "Text", "text": text})
}

fn section(id: &str, title: &str, content: &str) -> Value {
    json!({"id": id, "component": "Collapsible", "@catalogId": a2ui::Catalog::rho().id(),
        "title": title, "content": content})
}

fn field(id: &str, path: &str) -> Value {
    json!({"id": id, "component": "TextField", "label": id, "value": {"@path": path}})
}

/// A picker at `path` of `options`, by label and value.
fn picker(id: &str, path: &str, options: &[(&str, &str)]) -> Value {
    let options: Vec<_> = (options.iter())
        .map(|(label, value)| json!({"label": label, "value": value}))
        .collect();
    json!({"id": id, "component": "ChoicePicker", "options": options, "value": {"@path": path}})
}

const STORES: &[(&str, &str)] = &[("File", "file"), ("Keyring", "keyring")];

/// A question with two choices, and a field.
fn board() -> Value {
    json!([
        column("root", &["store", "reason"]),
        picker("store", "/a/store", STORES),
        field("reason", "/a/reason"),
    ])
}

/// A session's calls on surface "s", and a store that follows it.
struct Followed {
    calls: Vec<Vec<Value>>,
    store: SurfaceStore,
}

impl Followed {
    fn new(call: Vec<Value>) -> Self {
        let mut followed = Self {
            calls: Vec::new(),
            store: SurfaceStore::default(),
        };
        followed.call(call);
        followed
    }

    fn show(&mut self, at: usize) {
        show(&mut self.store, at, self.calls[at].clone(), false);
    }

    /// The agent calls the tool as the app follows.
    fn call(&mut self, messages: Vec<Value>) {
        self.calls.push(messages);
        self.show(self.calls.len() - 1);
        self.store.settle();
    }

    fn enter(&mut self, path: &str, value: Value) {
        self.store.write("s", &at(path), value);
    }

    /// Starts a new store, as an app started later does, with what this one
    /// would save.
    fn close(&mut self) {
        let unsent: Vec<_> = (self.store.entered())
            .filter(|entered| !entered.is_taken())
            .collect();
        let saved = serde_json::to_string(&unsent).expect("it is JSON");
        let entered: Vec<Entered> = serde_json::from_str(&saved).expect("it reads back");
        self.store = SurfaceStore::default();
        self.store.put_back(entered);
    }

    /// Closes the app, and follows the session from its start.
    fn reopen(&mut self) {
        self.close();
        for at in 0..self.calls.len() {
            self.show(at);
        }
        self.store.settle();
    }

    fn kept(&self) -> Vec<String> {
        kept(&self.store)
    }

    fn data(&self) -> Value {
        data(&self.store)
    }
}

fn show(store: &mut SurfaceStore, call: usize, messages: Vec<Value>, may_be_whole: bool) {
    store.show(PlacedSurface {
        shown: SurfaceRef {
            call: format!("call-{call}"),
            surface: "s".to_owned(),
        },
        messages,
        may_be_whole,
    });
}

fn at(path: &str) -> Pointer {
    Pointer::parse(path).expect("a pointer")
}

/// The places of what `store` has as unsent.
fn kept(store: &SurfaceStore) -> Vec<String> {
    let unsent = store.entered().filter(|entered| !entered.is_taken());
    let places = unsent.map(|entered| {
        serde_json::to_value(entered).expect("it is JSON")["place"]
            .as_str()
            .expect("a place")
            .to_owned()
    });
    places.collect()
}

fn data(store: &SurfaceStore) -> Value {
    store.data("s").cloned().unwrap_or_default()
}

/// A choice goes back into a surface built anew, unless it is out of date:
/// an answer nobody sees would go with the next one.
#[test]
fn a_choice_goes_back_unless_it_is_out_of_date() {
    let chosen = json!(["file"]);
    let cases = [
        ("nothing new", None, Some(&chosen)),
        (
            "the agent wrote elsewhere",
            Some(wrote("/a/reason", &json!("agent's"))),
            Some(&chosen),
        ),
        // It may ask something else at the same place.
        ("made again", Some(made_again(&board())), None),
        (
            "in a closed section",
            Some(changed(&json!([
                column("root", &["item"]),
                section("item", "Store", "store"),
            ]))),
            Some(&chosen),
        ),
        (
            "the agent wrote its place",
            Some(wrote("/a/store", &json!(["keyring"]))),
            Some(&json!(["keyring"])),
        ),
        (
            "its item is gone",
            Some(changed(&json!([column("root", &["reason"])]))),
            None,
        ),
        (
            "its option is gone",
            Some(changed(&json!([picker(
                "store",
                "/a/store",
                &[("Keyring", "keyring")]
            )]))),
            None,
        ),
    ];
    for (name, later, expected) in cases {
        let mut followed = Followed::new(made(&board(), false));
        followed.enter("/a/store", chosen.clone());
        // Made while no app followed.
        followed.calls.extend(later);
        followed.reopen();
        let kept: &[&str] = if expected == Some(&chosen) {
            &["/a/store"]
        } else {
            &[]
        };
        assert_eq!(followed.data().pointer("/a/store"), expected, "{name}");
        assert_eq!(followed.kept(), kept, "{name}");
    }
}

/// While the app follows, what the agent writes or takes away isn't kept,
/// also when it writes the nothing that was there before.
#[test]
fn an_agents_write_ends_what_is_kept_there() {
    let cases: [(Vec<Value>, &[&str]); 5] = [
        (wrote("/other", &json!(1)), &["/a/reason", "/a/store"]),
        (wrote("/a/store", &Value::Null), &["/a/reason"]),
        (changed(&json!([column("root", &["store"])])), &["/a/store"]),
        (wrote("/a", &json!({})), &[]),
        (made_again(&board()), &[]),
    ];
    for (later, expected) in cases {
        let mut followed = Followed::new(made(&board(), false));
        followed.enter("/a/store", json!(["file"]));
        followed.enter("/a/reason", json!("typed"));
        let name = format!("{later:?}");
        followed.call(later);
        assert_eq!(followed.kept(), expected, "{name}");
    }
}

/// Amid a replay the surface is older than what was entered on it, so
/// nothing is dropped before its end. A surface that isn't there leaves its
/// values for later, also one that a call changes there.
#[test]
fn a_value_is_judged_once_the_replay_is_over() {
    let mut followed = Followed::new(made(&json!([field("root", "/title")]), false));
    followed.call(changed(&json!([
        column("root", &["title", "note"]),
        field("title", "/title"),
        field("note", "/note"),
    ])));
    followed.enter("/note", json!("typed"));
    followed.close();
    followed.show(0);
    followed.enter("/title", json!("typed amid the replay"));
    assert_eq!(followed.kept(), ["/note", "/title"]);
    followed.show(1);
    followed.store.settle();
    let both = json!({"title": "typed amid the replay", "note": "typed"});
    assert_eq!(followed.data(), both);

    let update = changed(&json!([field("note", "/note")]));
    let calls = std::mem::replace(&mut followed.calls, vec![update]);
    followed.reopen();
    assert_eq!(followed.kept(), ["/note", "/title"]);
    followed.calls = calls;
    followed.reopen();
    assert_eq!(followed.data(), both);
}

/// Of two values, one for a part of the other, the one entered last stands,
/// also amid a replay.
#[test]
fn a_value_replaces_those_around_it_and_in_it() {
    for (first, then) in [("/a", "/a/0"), ("/a/0", "/a")] {
        let value = |path| match path {
            "/a" => json!(["file"]),
            _ => json!("typed"),
        };
        let mut followed = Followed::new(made(
            &json!([
                column("root", &["pick", "part"]),
                picker("pick", "/a", STORES),
                field("part", "/a/0"),
            ]),
            false,
        ));
        followed.enter(first, value(first));
        followed.close();
        followed.show(0);
        followed.enter(then, value(then));
        followed.store.settle();
        assert_eq!(followed.kept(), [then]);
        assert_eq!(followed.data().pointer(then), Some(&value(then)));
    }
}

/// Of several choices those still offered go back, also when two pickers
/// share them, and so does what was entered in controls that only another
/// value brings up.
#[test]
fn a_value_that_another_brings_up_goes_back_too() {
    let mut followed = Followed::new(made(
        &json!([
            column("root", &["kinds", "picked", "extras"]),
            picker("kinds", "/kinds", &[("Extra", "x")]),
            picker("picked", "/a/picked", &[("A", "a"), ("B", "b")]),
            {"id": "extras", "component": "List",
                "children": {"componentId": "extra", "path": "/kinds"}},
            column("extra", &["more", "why"]),
            picker("more", "/a/picked", &[("C", "c")]),
            field("why", "/a/why"),
        ]),
        false,
    ));
    followed.enter("/kinds", json!(["x"]));
    followed.enter("/a/picked", json!(["a", "b", "c"]));
    followed.enter("/a/why", json!("typed"));
    let fewer = picker("picked", "/a/picked", &[("A", "a")]);
    followed.calls.push(changed(&json!([fewer])));
    followed.reopen();
    assert_eq!(followed.kept(), ["/a/picked", "/a/why", "/kinds"]);
    assert_eq!(
        followed.data(),
        json!({"kinds": ["x"], "a": {"picked": ["a", "c"], "why": "typed"}})
    );
}

/// Once the session took an event, the values it carried are unsent no more,
/// however it is bound to them, and no others. One changed on its way still
/// is.
#[test]
fn a_sent_value_is_kept_no_longer() {
    let cases: [(Value, bool, &[&str]); 8] = [
        (
            json!({"context": {"a": {"@path": "/a"}}}),
            false,
            &["/note"],
        ),
        (
            json!({"context": {"store": {"@path": "/a/store"}}}),
            false,
            &["/a/reason", "/note"],
        ),
        (
            json!({"context": {"first": {"@path": "/a/store/0"}}}),
            false,
            &["/a/reason", "/note"],
        ),
        (
            json!({"context": {"text": {"@call": "formatString",
                "args": {"value": "because ${/a/reason}"}}}}),
            false,
            &["/a/store", "/note"],
        ),
        (json!({}), false, &["/a/reason", "/a/store", "/note"]),
        (
            json!({"userMessage": {"@path": "/note"}}),
            false,
            &["/a/reason", "/a/store"],
        ),
        (json!({}), true, &[]),
        (json!({"context": {"a": {"@path": "/a"}}}), true, &[]),
    ];
    for (mut event, sends_data, expected) in cases {
        event["name"] = json!("answers");
        let mut parts = board();
        let parts = parts.as_array_mut().expect("a list");
        parts[0] = column("root", &["store", "reason", "note", "send"]);
        parts.extend([
            field("note", "/note"),
            json!({"id": "send", "component": "Button", "child": "label",
                "action": {"event": &event}}),
            text("label", "Send"),
        ]);
        let mut followed = Followed::new(made(&json!(parts), sends_data));
        followed.enter("/a/store", json!(["file"]));
        followed.enter("/a/reason", json!("typed"));
        followed.enter("/note", json!("typed"));
        let tree = followed.store.tree("s").expect("the surface");
        let button = tree.root.descendants().find_map(|node| match node {
            Node::Button(button) => Some(button),
            _ => None,
        });
        let button = button.expect("a button");
        let action = button.action.as_ref().expect("it sends");
        let sent = followed.store.act("s", &button.target, action).send;
        let sent = sent.expect("an event");
        // Until the session took it.
        assert_eq!(followed.kept().len(), 3, "{event}");
        followed.store.taken(&sent);
        assert_eq!(followed.kept(), expected, "{event}, {sends_data}");

        // It stays on the surface where its control still shows it as sent.
        followed
            .store
            .forget_taken(|_, place| *place == at("/note"));
        let left = followed
            .store
            .entered()
            .filter(|entered| entered.is_taken());
        let holds_note = !expected.contains(&"/note");
        assert_eq!(left.count(), usize::from(holds_note), "{event}");

        followed.enter("/note", json!("typed"));
        let sent = followed.store.act("s", &button.target, action).send;
        followed.enter("/note", json!("typed since"));
        followed.store.taken(&sent.expect("an event"));
        assert!(followed.kept().contains(&"/note".to_owned()), "{event}");
    }
}

/// A password is in nothing an app saves or hands on: not from its field,
/// nor from another control at its place or around it, nor one entered amid
/// a replay whose next call makes the field plain, or before the agent made
/// it a password's.
#[test]
fn a_password_is_never_kept() {
    let obscured = json!({"id": "token", "component": "TextField", "label": "Token",
        "variant": "obscured", "value": {"@path": "/login/token"}});
    let mut followed = Followed::new(made(
        &json!([
            column("root", &["token", "again", "whole"]),
            obscured,
            field("again", "/login/token"),
            field("whole", "/login"),
        ]),
        false,
    ));
    for path in ["/login/token", "/login"] {
        followed.enter(path, json!("hunter2"));
        assert_eq!(followed.store.entered().count(), 0, "{path}");
        assert!(!followed.store.keeps("s", &at(path)), "{path}");
    }
    assert_eq!(followed.data(), json!({"login": "hunter2"}));

    let plain = changed(&json!([column("root", &["again"])]));
    followed.calls.push(plain);
    followed.close();
    followed.show(0);
    followed.enter("/login/token", json!("hunter2"));
    followed.show(1);
    followed.store.settle();
    assert_eq!(followed.store.entered().count(), 0);

    followed.enter("/login/token", json!("plain"));
    assert_eq!(followed.kept(), ["/login/token"]);
    followed
        .calls
        .push(changed(&json!([column("root", &["token"])])));
    followed.reopen();
    assert_eq!(followed.store.entered().count(), 0);
}

/// What a surface too large to read whole leaves out may be a password
/// field.
#[test]
fn a_surface_too_large_to_read_keeps_nothing() {
    let mut followed = Followed::new(made(
        &json!([
            column("root", &["reason", "rows"]),
            field("reason", "/reason"),
            {"id": "rows", "component": "List", "children": {"componentId": "row", "path": "/rows"}},
            text("row", "row"),
        ]),
        false,
    ));
    followed.enter("/reason", json!("typed"));
    assert_eq!(followed.kept(), ["/reason"]);
    followed.call(wrote("/rows", &json!(vec![0; 2_000])));
    assert_eq!(followed.kept(), Vec::<String>::new());
    followed.enter("/reason", json!("typed"));
    assert_eq!(followed.kept(), Vec::<String>::new());
}

/// A row of a list that the agent changed may stand for another item.
#[test]
fn a_value_in_a_row_is_dropped_once_the_agent_changed_the_list() {
    let list = json!([
        {"id": "root", "component": "List", "children": {"componentId": "name", "path": "/people"}},
        {"id": "name", "component": "TextField", "label": "Name", "value": {"@path": "name"}},
    ]);
    let people = |ids: [&str; 2]| wrote("/people", &json!(ids.map(|id| json!({"id": id}))));
    for (later, expected) in [
        (None, json!("typed")),
        (Some(people(["bob", "ann"])), Value::Null),
    ] {
        let mut followed = Followed::new(made(&list, false));
        followed.call(people(["ann", "bob"]));
        followed.enter("/people/1/name", json!("typed"));
        let name = format!("{later:?}");
        followed.calls.extend(later);
        followed.reopen();
        assert_eq!(followed.data()["people"][1]["name"], expected, "{name}");
    }
}

/// A window of the session may not hold the call a value was last seen
/// under. The first call there brings the surface whole, as if it made it.
/// The value then goes back only under the question it was given to.
#[test]
fn a_value_whose_call_is_not_loaded_goes_back_under_the_same_question_only() {
    let whole = |group: &str, title: &str, body: &str, options: &[(&str, &str)]| {
        json!([
            column("root", &["header", "group"]),
            text("header", title),
            section("group", group, "q1"),
            section("q1", title, "q1_body"),
            column("q1_body", &["why", "echo", "pick"]),
            // It says something else with the choice than without.
            {"id": "echo", "component": "Text", "text": {"@path": "/a/q1"}},
            text("why", body),
            picker("pick", "/a/q1", options),
        ])
    };
    let asked = || whole("Sign-in", "Which store?", "It holds the token.", STORES);
    let mut header_changed = asked();
    header_changed[1] = text("header", "1 left");
    let mut agent_wrote = made(&asked(), false);
    agent_wrote.extend(wrote("/a/q1", &json!(["keyring"])));
    let relabeled = [("File (my pick)", "file"), ("Keyring", "keyring")];
    let revalued = [("File", "file"), ("Keyring", "ring")];
    let title = whole("Sign-in", "Which cache?", "It holds the token.", STORES);
    let group = whole("Sync", "Which store?", "It holds the token.", STORES);
    let body = whole("Sign-in", "Which store?", "It holds the cache.", STORES);
    let label = whole("Sign-in", "Which store?", "It holds the token.", &relabeled);
    let value = whole("Sign-in", "Which store?", "It holds the token.", &revalued);
    // (what differs, the calls loaded, whether the first may bring it whole,
    // whether the choice goes back)
    let cases = [
        ("nothing", vec![made(&asked(), false)], true, true),
        (
            "another part of the board",
            vec![made(&header_changed, false)],
            true,
            true,
        ),
        ("the title", vec![made(&title, false)], true, false),
        ("the group's title", vec![made(&group, false)], true, false),
        ("the details", vec![made(&body, false)], true, false),
        ("a label", vec![made(&label, false)], true, false),
        ("a value", vec![made(&value, false)], true, false),
        ("the agent's own value", vec![agent_wrote], true, false),
        (
            "made again since",
            vec![made(&asked(), false), made_again(&asked())],
            true,
            false,
        ),
        // As brought live, where another client's view may have been.
        (
            "brought with a delete",
            vec![made_again(&asked())],
            true,
            true,
        ),
        (
            "made with a delete",
            vec![made_again(&asked())],
            false,
            false,
        ),
    ];
    for (name, loaded, may_be_whole, goes_back) in cases {
        let mut followed = Followed::new(made(&asked(), false));
        followed.enter("/a/q1", json!(["file"]));
        followed.close();
        for (at, messages) in loaded.into_iter().enumerate() {
            show(
                &mut followed.store,
                10 + at,
                messages,
                may_be_whole && at == 0,
            );
        }
        followed.store.settle();
        let expected: &[&str] = if goes_back { &["/a/q1"] } else { &[] };
        assert_eq!(followed.kept(), expected, "{name}");
        let chosen = followed.data().pointer("/a/q1") == Some(&json!(["file"]));
        assert_eq!(chosen, goes_back, "{name}");
    }
}

/// An app that only shows surfaces, writes and acts, as one did before
/// anything was kept, gets the same surfaces: nothing is taken off one or
/// put into it.
#[test]
fn surfaces_are_as_written_for_an_app_that_never_settles() {
    let mut followed = Followed::new(made(&board(), false));
    let mut store = SurfaceStore::default();
    show(&mut store, 0, followed.calls.remove(0), false);
    store.write("s", &at("/a/store"), json!(["file"]));
    let gone = changed(&json!([column("root", &["reason"])]));
    show(&mut store, 1, gone, false);
    store.write("s", &at("/a/reason"), json!("typed"));
    assert_eq!(
        data(&store),
        json!({"a": {"store": ["file"], "reason": "typed"}})
    );
    show(&mut store, 2, made_again(&board()), false);
    assert_eq!(data(&store), json!({}));
}
