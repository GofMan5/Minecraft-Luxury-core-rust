//! Diffs the port against `tests/fixtures/*.txt`, which `tools/vectors/brigadier/Driver.java`
//! records from the real brigadier 1.3.11 jar. `tree()` mirrors the driver's tree; inputs are read
//! back from the fixture headers, every other line is re-rendered here and must match byte for byte.

use std::sync::{Arc, Mutex};

use lux_brigadier::arguments::{
    ArgumentParseError, ArgumentType, bool_arg, double_arg, float_arg_range, get_bool, get_double,
    get_float, get_integer, get_long, get_string, greedy_string, integer, integer_range,
    long_arg_range, string, word,
};
use lux_brigadier::context::CommandContextBuilder;
use lux_brigadier::exceptions::SimpleCommandExceptionType;
use lux_brigadier::suggestion::Suggestions;
use lux_brigadier::{
    ArgumentBuilder, CommandDispatcher, CommandNode, ImmutableStringReader, LiteralMessage,
    StringReader, argument, literal,
};

static BOOM: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("boom"));

type Log = Arc<Mutex<Vec<String>>>;

fn tree(log: &Log) -> CommandDispatcher<i32> {
    let mut d = CommandDispatcher::new();
    d.register(
        literal("int")
            .then(argument("i", integer_range(-10, 10)).executes(|c| Ok(get_integer(c, "i")))),
    );
    d.register(
        literal("long")
            .then(argument("l", long_arg_range(-10, 10)).executes(|c| Ok(get_long(c, "l") as i32))),
    );
    d.register(
        literal("float").then(
            argument("f", float_arg_range(-1.5, 2.5))
                .executes(|c| Ok((get_float(c, "f") * 100.0) as i32)),
        ),
    );
    d.register(
        literal("double")
            .then(argument("d", double_arg()).executes(|c| Ok((get_double(c, "d") * 10.0) as i32))),
    );
    d.register(
        literal("bool")
            .then(argument("b", bool_arg()).executes(|c| Ok(i32::from(get_bool(c, "b"))))),
    );
    d.register(
        literal("word").then(argument("w", word()).executes(|c| Ok(java_len(&get_string(c, "w"))))),
    );
    d.register(
        literal("quoted")
            .then(argument("s", string()).executes(|c| Ok(java_len(&get_string(c, "s"))))),
    );
    d.register(
        literal("greedy")
            .then(argument("g", greedy_string()).executes(|c| Ok(java_len(&get_string(c, "g"))))),
    );
    d.register(
        literal("admin")
            .requires(|s: &i32| *s >= 2)
            .executes(|_| Ok(42))
            .then(literal("kick").then(argument("target", word()).executes(|_| Ok(7)))),
    );
    d.register(
        literal("opt").executes(|_| Ok(1)).then(
            argument("a", integer())
                .executes(|c| Ok(get_integer(c, "a")))
                .then(argument("b", integer()).then(
                    literal("end").executes(|c| Ok(get_integer(c, "a") + get_integer(c, "b"))),
                )),
        ),
    );
    let root = Arc::clone(d.get_root());
    let int_node = root.get_child("int").unwrap();
    d.register(literal("again").redirect(Arc::clone(&root)));
    d.register(literal("alias").redirect(int_node));
    d.register(literal("as").then(
        argument("n", integer()).redirect_with(Arc::clone(&root), |c| Ok(get_integer(c, "n"))),
    ));
    d.register(literal("fork").fork(root, |_| Ok(vec![1, 2, 3])));
    d.register(literal("fail").executes(|_| Err(BOOM.create())));
    d.register(
        literal("suggest").then(
            argument("x", word())
                .suggests(|_, mut b| {
                    b.suggest("alpha");
                    b.suggest_with_tooltip("beta", Some(LiteralMessage::of("B")));
                    b.suggest_int(5);
                    Ok(b.build())
                })
                .executes(|_| Ok(3)),
        ),
    );
    d.register(literal("MiXeD").executes(|_| Ok(9)));
    d.register(literal("empty"));
    d.register(
        literal("amb")
            .then(argument("a", integer()).executes(|_| Ok(1)))
            .then(argument("b", word()).executes(|_| Ok(2)))
            .then(literal("1").executes(|_| Ok(3))),
    );
    let log = Arc::clone(log);
    d.set_consumer(Arc::new(move |_, ok, r| {
        log.lock().unwrap().push(format!("  consumer {ok} {r}"))
    }));
    d
}

/// `String.length()`.
fn java_len(s: &str) -> i32 {
    s.encode_utf16().count() as i32
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Renders every header line of `name` with `render` and diffs the result against the file.
fn check(name: &str, header: &str, mut render: impl FnMut(&str, &mut Vec<String>)) {
    let want = fixture(name);
    let mut got = Vec::new();
    for line in want.lines().filter(|l| l.starts_with(header)) {
        got.push(line.to_owned());
        render(&line[header.len()..], &mut got);
    }
    let got = got.join("\n") + "\n";
    for (i, (g, w)) in got.lines().zip(want.lines()).enumerate() {
        assert_eq!(g, w, "{name}:{}", i + 1);
    }
    assert_eq!(
        got.lines().count(),
        want.lines().count(),
        "{name}: line count"
    );
}

/// `"0 [input]..."` -> `(0, "input", rest)`.
fn split_header(h: &str) -> (i32, &str, &str) {
    let (source, rest) = h.split_once(" [").unwrap();
    let (input, rest) = rest.rsplit_once(']').unwrap();
    (source.parse().unwrap(), input, rest)
}

fn range(s: usize, e: usize) -> String {
    format!("{s}..{e}")
}

fn render_context(out: &mut Vec<String>, label: &str, c: &CommandContextBuilder<i32>) {
    let nodes: Vec<String> = c
        .get_nodes()
        .iter()
        .map(|n| {
            format!(
                "{}@{}",
                n.get_node().get_name(),
                range(n.get_range().get_start(), n.get_range().get_end())
            )
        })
        .collect();
    let args: Vec<String> = c
        .get_arguments()
        .iter()
        .map(|(k, v)| {
            format!(
                "{k}@{}",
                range(v.get_range().get_start(), v.get_range().get_end())
            )
        })
        .collect();
    let r = c.get_range();
    out.push(format!(
        "  {label} range={} nodes=[{}] args=[{}]",
        range(r.get_start(), r.get_end()),
        nodes.join(", "),
        args.join(", ")
    ));
    if let Some(child) = c.get_child() {
        render_context(out, "child", child);
    }
}

#[test]
fn dispatch() {
    let log = Log::default();
    let d = tree(&log);
    check("dispatch.txt", "case ", |h, out| {
        let (source, input, _) = split_header(h);
        let p = d.parse(input, source);
        out.push(format!("  reader cursor={}", p.get_reader().get_cursor()));
        render_context(out, "context", p.get_context());
        for (node, e) in p.get_exceptions() {
            out.push(format!("  error {}: {}", node.get_name(), e.get_message()));
        }
        log.lock().unwrap().clear();
        let result = match d.execute_parse(&p) {
            Ok(r) => format!("ok {r}"),
            Err(e) => format!("err {} @{}", e.get_message(), e.get_cursor()),
        };
        out.append(&mut log.lock().unwrap());
        out.push(format!("  exec {result}"));
    });
}

fn render_suggestions(s: &Suggestions) -> String {
    let list: Vec<String> = s
        .get_list()
        .iter()
        .map(|x| {
            let tooltip = x
                .get_tooltip()
                .map(|t| format!("({})", t.get_string()))
                .unwrap_or_default();
            format!(
                "{}:{}{tooltip}",
                range(x.get_range().get_start(), x.get_range().get_end()),
                x.get_text()
            )
        })
        .collect();
    format!(
        "  {} [{}]",
        range(s.get_range().get_start(), s.get_range().get_end()),
        list.join(", ")
    )
}

#[test]
fn suggest() {
    let d = tree(&Log::default());
    check("suggest.txt", "suggest ", |h, out| {
        let (source, input, rest) = split_header(h);
        let cursor = rest.trim_start_matches(" @").parse().unwrap();
        out.push(render_suggestions(
            &d.get_completion_suggestions_at(&d.parse(input, source), cursor),
        ));
    });
}

#[test]
fn usage() {
    let d = tree(&Log::default());
    let mut got = Vec::new();
    let show = |path: &[&str]| format!("[{}]", path.join(", "));
    for path in [&[][..], &["admin"], &["opt"], &["amb"]] {
        let node = d.find_node(path).unwrap();
        for source in [0, 2] {
            for restricted in [false, true] {
                got.push(format!("all {} {source} {restricted}", show(path)));
                got.extend(
                    d.get_all_usage(&node, &source, restricted)
                        .iter()
                        .map(|l| format!("  [{l}]")),
                );
            }
            got.push(format!("smart {} {source}", show(path)));
            got.extend(
                d.get_smart_usage(&node, &source)
                    .iter()
                    .map(|(n, u)| format!("  {} [{u}]", n.get_name())),
            );
        }
    }
    for path in [
        &["admin", "kick", "target"][..],
        &["opt", "a", "b", "end"],
        &["again"],
        &["nope"],
        &[],
    ] {
        let found = d.find_node(path).map_or("none".to_owned(), |n| {
            let p = d.get_path(&n);
            format!("[{}]", p.join(", "))
        });
        got.push(format!("path {} -> {found}", show(path)));
    }
    d.find_ambiguities(
        &mut |parent: &Arc<CommandNode<i32>>,
              child: &Arc<CommandNode<i32>>,
              sibling: &Arc<CommandNode<i32>>,
              inputs: &lux_jcompat::JavaHashSet<String>| {
            let inputs: Vec<&str> = inputs.iter().map(String::as_str).collect();
            got.push(format!(
                "ambiguity {} {} {} [{}]",
                parent.get_name(),
                child.get_name(),
                sibling.get_name(),
                inputs.join(", ")
            ));
        },
    );
    let want = fixture("usage.txt");
    assert_eq!(got, want.lines().collect::<Vec<_>>());
}

#[test]
fn reader() {
    let want = fixture("reader.txt");
    let mut n = 0;
    for line in want.lines() {
        let mut cols = line.split('\t');
        let (op, input, expected) = (
            cols.next().unwrap(),
            cols.next().unwrap(),
            cols.next().unwrap(),
        );
        let input = &input[1..input.len() - 1];
        let mut r = StringReader::new(input);
        let result = match op {
            "int" => r.read_int().map(|v| v.to_string()),
            "long" => r.read_long().map(|v| v.to_string()),
            "double" => r.read_double().map(|v| format!("{:016x}", v.to_bits())),
            "float" => r.read_float().map(|v| format!("{:08x}", v.to_bits())),
            "bool" => r.read_boolean().map(|v| v.to_string()),
            "quoted" => r.read_quoted_string().map(|v| format!("[{v}]")),
            "unquoted" => Ok(format!("[{}]", r.read_unquoted_string())),
            "string" => r.read_string().map(|v| format!("[{v}]")),
            "ws_int" => {
                r.skip_whitespace();
                r.read_int().map(|v| v.to_string())
            }
            _ => unreachable!("{op}"),
        };
        let got = match result {
            Ok(v) => format!("ok {v}"),
            Err(e) => format!("err {}", e.get_message()),
        };
        assert_eq!(
            format!("{got} @{}", r.get_cursor()),
            expected,
            "{op} [{input}]"
        );
        n += 1;
    }
    assert!(n > 300);
}

#[test]
fn register_example() {
    let d = CommandDispatcher::<()>::new();
    d.register(
        literal("foo").then(argument("bar", integer()).executes(|c| Ok(get_integer(c, "bar")))),
    );
    assert_eq!(d.execute("foo 12", ()).unwrap(), 12);
    assert_eq!(
        d.get_path(&d.find_node(&["foo", "bar"]).unwrap()),
        ["foo", "bar"]
    );
}

#[test]
#[should_panic(expected = "Cannot add children to a redirected node")]
fn then_after_redirect_panics() {
    let d = CommandDispatcher::<()>::new();
    let _ = literal("a")
        .redirect(Arc::clone(d.get_root()))
        .then(literal("b"));
}

#[test]
#[should_panic(expected = "Cannot forward a node with children")]
fn redirect_with_children_panics() {
    let d = CommandDispatcher::<()>::new();
    let _ = literal("a")
        .then(literal("b"))
        .redirect(Arc::clone(d.get_root()));
}

/// Java: `parseNodes` catches any `RuntimeException` from a node's parse and reports it as
/// `dispatcherParseException` with the exception's message, at the reader's cursor.
#[test]
fn runtime_error_in_parse_becomes_dispatcher_parse_exception() {
    struct Throws;
    impl std::fmt::Display for Throws {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("throws()")
        }
    }
    impl ArgumentType for Throws {
        type Output = ();
        fn parse(&self, reader: &mut StringReader) -> Result<(), ArgumentParseError> {
            reader.skip();
            Err(ArgumentParseError::Runtime("bad state".into()))
        }
    }
    let d = CommandDispatcher::<()>::new();
    d.register(literal("foo").then(argument("x", Throws).executes(|_| Ok(1))));
    let parse = d.parse("foo xyz", ());
    let errors = parse.get_exceptions();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].1.to_string(),
        "Could not parse command: bad state at position 5: foo x<--[HERE]"
    );
}
