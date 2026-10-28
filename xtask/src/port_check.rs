//! `cargo xtask port-check`: verify `// port:` anchors against the decompiled reference tree.

use crate::java_norm::{self, Member, Parsed};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(test)]
const PENDING: &str = "????????";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Check,
    Update,
    Deviations,
}

#[derive(Debug)]
struct Anchor {
    file: PathBuf,
    line: usize,
    class: String,
    method: Option<String>,
    hash: String,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub ported: usize,
    pub todo: usize,
    pub unanchored: usize,
}

pub struct Outcome {
    pub ok: bool,
    pub per_package: BTreeMap<String, Counts>,
    pub log: String,
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .with_context(|| dir.display().to_string())?
        .collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if e.file_type()?.is_dir() {
            if e.file_name() != "target" {
                rs_files(&p, out)?;
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    Ok(())
}

fn parse_anchor(file: &Path, line: usize, text: &str) -> Option<Anchor> {
    let t = text.trim_start();
    let rest = t
        .strip_prefix("//! port:")
        .or_else(|| t.strip_prefix("// port:"))?;
    let mut words = rest.split_whitespace();
    let target = words.next()?;
    let hash = words.find_map(|w| w.strip_prefix("h="))?.to_string();
    let (class, method) = match target.split_once('#') {
        Some((c, m)) => (c.to_string(), Some(m.to_string())),
        None => (target.to_string(), None),
    };
    Some(Anchor {
        file: file.to_path_buf(),
        line,
        class,
        method,
        hash,
    })
}

/// `todo_port!("a.b.C#m")` arguments on a line.
fn todo_targets(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("todo_port!(\"").filter_map(|(i, m)| {
        let s = &text[i + m.len()..];
        s.find('"').map(|e| &s[..e])
    })
}

fn package(class: &str) -> &str {
    class.rsplit_once('.').map_or("", |(p, _)| p)
}

/// Java source for a class plus the type path inside it: `a.b.C$D` → (`a/b/C.java`, [C, D]).
/// Searches `roots` in order; when no root has the file, the path under the first is returned.
fn class_file(roots: &[PathBuf], class: &str) -> (PathBuf, Vec<String>) {
    let (pkg, name) = class.rsplit_once('.').unwrap_or(("", class));
    let path: Vec<String> = name.split('$').map(str::to_string).collect();
    let mut rel = PathBuf::new();
    for part in pkg.split('.').filter(|p| !p.is_empty()) {
        rel.push(part);
    }
    rel.push(format!("{}.java", path[0]));
    let file = roots
        .iter()
        .map(|r| r.join(&rel))
        .find(|f| f.is_file())
        .unwrap_or_else(|| roots.first().map_or(rel.clone(), |r| r.join(&rel)));
    (file, path)
}

/// Methods of `ty` matching `name` or `name(T1,T2)`.
fn pick<'m>(methods: &'m [Member], want: &str) -> Vec<&'m Member> {
    methods
        .iter()
        .filter(|m| {
            if want.contains('(') {
                m.signature() == want
            } else {
                m.name == want
            }
        })
        .collect()
}

/// Text of the anchored class or method in `src`.
fn locate(src: &[PathBuf], class: &str, method: Option<&str>) -> Result<String> {
    let (file, path) = class_file(src, class);
    let text = fs::read_to_string(&file)
        .with_context(|| format!("{class}: cannot read {}", file.display()))?;
    let p = Parsed::new(&text);
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let ty = p
        .find_type(&path)
        .with_context(|| format!("{class}: type not found in {}", file.display()))?;
    let Some(want) = method else {
        return Ok(p.text(&ty.tokens).to_string());
    };
    let methods = p.methods(&ty);
    match pick(&methods, want).as_slice() {
        [m] => Ok(p.text(&m.tokens).to_string()),
        [] => match p.fields(&ty).iter().find(|f| f.name == want) {
            Some(f) => Ok(p.text(&f.tokens).to_string()),
            None => bail!("{class}#{want}: method not found"),
        },
        many => {
            let sigs: Vec<String> = many.iter().map(|m| m.signature()).collect();
            bail!(
                "{class}#{want}: overloaded, anchor one of {}",
                sigs.join(" ")
            )
        }
    }
}

pub fn run(
    crates: &Path,
    src: &[PathBuf],
    old_src: Option<&[PathBuf]>,
    mode: Mode,
) -> Result<Outcome> {
    let mut files = Vec::new();
    rs_files(crates, &mut files)?;

    let mut anchors = Vec::new();
    let mut todos: Vec<String> = Vec::new();
    let mut log = String::new();
    for f in &files {
        let text = fs::read_to_string(f)?;
        for (i, line) in text.lines().enumerate() {
            anchors.extend(parse_anchor(f, i + 1, line));
            todos.extend(todo_targets(line).map(str::to_string));
            if mode == Mode::Deviations
                && let Some(d) = line.trim_start().strip_prefix("// deviation:")
            {
                writeln!(log, "{}:{}: {}", f.display(), i + 1, d.trim())?;
            }
        }
    }

    let mut ok = true;
    let mut per_package: BTreeMap<String, Counts> = BTreeMap::new();
    let mut fixes: BTreeMap<&Path, Vec<(usize, &str, String)>> = BTreeMap::new();
    for a in &anchors {
        let target = match &a.method {
            Some(m) => format!("{}#{m}", a.class),
            None => a.class.clone(),
        };
        if a.method.is_some() {
            per_package
                .entry(package(&a.class).to_string())
                .or_default()
                .ported += 1;
        }
        if mode == Mode::Deviations {
            continue;
        }
        // deviation: JDK classes (java.*) have no source in the reference tree; their anchors
        // are counted but not hashed. Vectors from the JVM are what pins them.
        if a.class.starts_with("java.") && !class_file(src, &a.class).0.is_file() {
            continue;
        }
        let body = match locate(src, &a.class, a.method.as_deref()) {
            Ok(b) => b,
            Err(e) => {
                ok = false;
                writeln!(log, "{}:{}: {e:#}", a.file.display(), a.line)?;
                continue;
            }
        };
        let new = java_norm::hash(&body);
        if new == a.hash {
            continue;
        }
        if mode == Mode::Update {
            writeln!(log, "updated {target}: {} -> {new}", a.hash)?;
            fixes
                .entry(&a.file)
                .or_default()
                .push((a.line, &a.hash, new));
            continue;
        }
        ok = false;
        writeln!(
            log,
            "{}:{}: {target}: h={} now h={new}",
            a.file.display(),
            a.line,
            a.hash
        )?;
        match old_src.map(|o| locate(o, &a.class, a.method.as_deref())) {
            Some(Ok(old)) => log.push_str(&line_diff(&old, &body)),
            _ => {
                for l in body.lines() {
                    writeln!(log, "  {l}")?;
                }
            }
        }
    }

    for (file, edits) in fixes {
        let text = fs::read_to_string(file)?;
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        for (line, old, new) in edits {
            let l = &mut lines[line - 1];
            *l = l.replacen(&format!("h={old}"), &format!("h={new}"), 1);
        }
        fs::write(file, lines.join("\n"))?;
    }

    for t in &todos {
        per_package
            .entry(package(t.split('#').next().unwrap_or(t)).to_string())
            .or_default()
            .todo += 1;
    }
    // Methods of class-anchored classes covered by neither an anchor nor a todo_port!.
    if mode != Mode::Deviations {
        for a in anchors.iter().filter(|a| a.method.is_none()) {
            let (file, path) = class_file(src, &a.class);
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let p = Parsed::new(&text);
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let Some(ty) = p.find_type(&path) else {
                continue;
            };
            let methods = p.methods(&ty);
            let covered = anchors
                .iter()
                .filter(|b| b.class == a.class)
                .filter_map(|b| b.method.clone())
                .chain(todos.iter().filter_map(|t| {
                    t.split_once('#')
                        .filter(|(c, _)| *c == a.class)
                        .map(|(_, m)| m.to_string())
                }))
                .collect::<Vec<_>>();
            let open = methods
                .iter()
                .filter(|m| {
                    !covered
                        .iter()
                        .any(|w| pick(std::slice::from_ref(m), w).len() == 1)
                })
                .count();
            per_package
                .entry(package(&a.class).to_string())
                .or_default()
                .unanchored += open;
        }
    }

    Ok(Outcome {
        ok,
        per_package,
        log,
    })
}

/// Minimal LCS line diff of two Java bodies, `-`/`+`/` ` prefixed.
fn line_diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out += &format!("  {}\n", a[i]);
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out += &format!("+ {}\n", b[j]);
            j += 1;
        } else {
            out += &format!("- {}\n", a[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic Java written for this test, not vanilla code.
    const FOO: &str = "package net.x;\n\npublic class Foo {\n   int a;\n\n   public int tick(int var1) {\n      return var1 + 1;\n   }\n\n   void tick(String s) { }\n\n   void idle() { }\n\n   void later() { }\n\n   static class In { void go() { } }\n}\n";

    fn tree(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("lux-port-check-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/net/x")).unwrap();
        fs::create_dir_all(root.join("crates/a/src")).unwrap();
        fs::write(root.join("src/net/x/Foo.java"), FOO).unwrap();
        fs::write(
            root.join("crates/a/src/foo.rs"),
            "//! port: net.x.Foo @26.3 h=????????\n\n// port: net.x.Foo#tick(int) h=????????\n// deviation: wraps instead of overflowing\nfn tick() {}\n\n// port: net.x.Foo$In#go h=????????\nfn go() { todo_port!(\"net.x.Foo#later\") }\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn update_then_check_then_drift() {
        let root = tree("drift");
        let (crates, src) = (root.join("crates"), root.join("src"));

        let r = run(&crates, std::slice::from_ref(&src), None, Mode::Check).unwrap();
        assert!(!r.ok, "pending hashes must fail check");

        let r = run(&crates, std::slice::from_ref(&src), None, Mode::Update).unwrap();
        assert!(r.ok, "{}", r.log);
        let rs = fs::read_to_string(crates.join("a/src/foo.rs")).unwrap();
        assert!(!rs.contains(PENDING), "{rs}");
        assert!(
            rs.contains(&format!(
                "h={}",
                java_norm::hash("public int tick(int var1) {\n return var1 + 1; }")
            )),
            "{rs}"
        );

        let r = run(&crates, std::slice::from_ref(&src), None, Mode::Check).unwrap();
        assert!(r.ok, "{}", r.log);
        // tick(int), In#go ported; later todo; tick(String) and idle unanchored.
        assert_eq!(
            r.per_package["net.x"],
            Counts {
                ported: 2,
                todo: 1,
                unanchored: 2
            }
        );

        // Comment and whitespace edits are not drift; renaming a vineflower local is not drift.
        fs::write(
            src.join("net/x/Foo.java"),
            FOO.replace("return var1 + 1;", "// note\n      return var7   + 1;")
                .replace("int var1", "int var7"),
        )
        .unwrap();
        // The class hash covers the whole body, so it moves only with real changes.
        assert!(
            run(&crates, std::slice::from_ref(&src), None, Mode::Check)
                .unwrap()
                .ok
        );

        let old = root.join("old");
        fs::create_dir_all(old.join("net/x")).unwrap();
        fs::copy(src.join("net/x/Foo.java"), old.join("net/x/Foo.java")).unwrap();
        fs::write(
            src.join("net/x/Foo.java"),
            FOO.replace("var1 + 1", "var1 + 2"),
        )
        .unwrap();
        let before = fs::read_to_string(crates.join("a/src/foo.rs")).unwrap();
        let r = run(
            &crates,
            std::slice::from_ref(&src),
            Some(std::slice::from_ref(&old)),
            Mode::Check,
        )
        .unwrap();
        assert!(!r.ok);
        assert!(r.log.contains("net.x.Foo#tick(int): h="), "{}", r.log);
        assert!(r.log.contains("+       return var1 + 2;"), "{}", r.log);
        assert_eq!(
            fs::read_to_string(crates.join("a/src/foo.rs")).unwrap(),
            before,
            "check never writes"
        );

        let r = run(&crates, std::slice::from_ref(&src), None, Mode::Deviations).unwrap();
        assert!(
            r.log.contains("foo.rs:4: wraps instead of overflowing"),
            "{}",
            r.log
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ambiguous_and_missing_targets_fail() {
        let root = tree("ambig");
        fs::write(
            root.join("crates/a/src/foo.rs"),
            "// port: net.x.Foo#tick h=????????\n// port: net.x.Foo#nope h=????????\n",
        )
        .unwrap();
        let r = run(
            &root.join("crates"),
            &[root.join("src")],
            None,
            Mode::Update,
        )
        .unwrap();
        assert!(!r.ok);
        assert!(
            r.log
                .contains("overloaded, anchor one of tick(int) tick(String)"),
            "{}",
            r.log
        );
        assert!(
            r.log.contains("net.x.Foo#nope: method not found"),
            "{}",
            r.log
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn later_roots_and_jdk_classes() {
        let root = tree("roots");
        let lib = root.join("lib");
        fs::create_dir_all(lib.join("com/y")).unwrap();
        fs::write(
            lib.join("com/y/Bar.java"),
            "package com.y;
class Bar { void run() { } static final T K = new T() { int f() { return 1; } }; }
",
        )
        .unwrap();
        fs::write(
            root.join("crates/a/src/foo.rs"),
            "// port: com.y.Bar#run h=????????
// port: com.y.Bar#K h=????????
// port: java.util.Nope#x h=????????
",
        )
        .unwrap();
        let roots = [root.join("src"), lib];
        assert!(
            run(&root.join("crates"), &roots, None, Mode::Update)
                .unwrap()
                .ok
        );
        let r = run(&root.join("crates"), &roots, None, Mode::Check).unwrap();
        assert!(r.ok, "{}", r.log);
        assert_eq!(r.per_package["java.util"].ported, 1);
        assert!(
            fs::read_to_string(root.join("crates/a/src/foo.rs"))
                .unwrap()
                .contains(&format!(
                    "#K h={}",
                    java_norm::hash("static final T K = new T() { int f() { return 1; } };")
                ))
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
