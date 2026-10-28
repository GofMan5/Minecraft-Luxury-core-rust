//! Java source normalisation and member lookup for port anchors (ARCHITECTURE §7.2).
//!
//! The hash is taken over the token stream: comments dropped, whitespace collapsed to one
//! space between tokens, vineflower locals (`var12`) renumbered by first appearance.

use sha2::{Digest, Sha256};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ident,
    Literal,
    Punct,
    Comment,
}

#[derive(Clone, Copy, Debug)]
pub struct Tok<'a> {
    pub kind: Kind,
    pub text: &'a str,
    pub start: usize,
}

impl Tok<'_> {
    fn is(&self, s: &str) -> bool {
        self.text == s && self.kind != Kind::Literal
    }
}

pub fn tokenize(src: &str) -> Vec<Tok<'_>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let start = i;
        let kind = if c.is_ascii_whitespace() {
            i += 1;
            continue;
        } else if src[i..].starts_with("//") {
            i = src[i..].find('\n').map_or(b.len(), |n| i + n);
            Kind::Comment
        } else if src[i..].starts_with("/*") {
            i = src[i + 2..].find("*/").map_or(b.len(), |n| i + 2 + n + 2);
            Kind::Comment
        } else if src[i..].starts_with("\"\"\"") {
            i += 3;
            while i < b.len() && !(src[i..].starts_with("\"\"\"") && b[i - 1] != b'\\') {
                i += 1;
            }
            i = (i + 3).min(b.len());
            Kind::Literal
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            Kind::Literal
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
            while i < b.len() {
                let d = b[i];
                let exp_sign =
                    (d == b'+' || d == b'-') && matches!(b[i - 1], b'e' | b'E' | b'p' | b'P');
                if !(d.is_ascii_alphanumeric() || d == b'_' || d == b'.' || exp_sign) {
                    break;
                }
                i += 1;
            }
            Kind::Literal
        } else if c == b'_' || c == b'$' || c.is_ascii_alphabetic() || c >= 0x80 {
            while i < b.len()
                && (b[i] == b'_' || b[i] == b'$' || b[i].is_ascii_alphanumeric() || b[i] >= 0x80)
            {
                i += 1;
            }
            Kind::Ident
        } else {
            i += 1;
            Kind::Punct
        };
        out.push(Tok {
            kind,
            text: &src[start..i],
            start,
        });
    }
    out
}

/// Normalised form of a Java fragment: the string that gets hashed.
pub fn normalize(src: &str) -> String {
    let mut vars: Vec<&str> = Vec::new();
    let mut out = String::new();
    for t in tokenize(src) {
        if t.kind == Kind::Comment {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let is_var = t.kind == Kind::Ident
            && t.text.len() > 3
            && t.text.starts_with("var")
            && t.text[3..].bytes().all(|d| d.is_ascii_digit());
        if is_var {
            let n = vars.iter().position(|v| *v == t.text).unwrap_or_else(|| {
                vars.push(t.text);
                vars.len() - 1
            });
            out.push_str(&format!("var#{n}"));
        } else {
            out.push_str(t.text);
        }
    }
    out
}

/// First 8 hex digits of SHA-256 over the normalised fragment.
pub fn hash(src: &str) -> String {
    Sha256::digest(normalize(src).as_bytes())[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MemberKind {
    Method,
    Type,
    /// Field with an initializer (`static final X NAME = …;`), hashed whole.
    Field,
    Other,
}

/// A class-body member. `tokens` indexes the comment-free token list given to [`members`].
#[derive(Clone, Debug)]
pub struct Member {
    pub kind: MemberKind,
    pub name: String,
    /// Erased simple parameter types, methods only: `["int", "List", "String..."]`.
    pub params: Vec<String>,
    pub tokens: Range<usize>,
    /// Body block `{ … }` (exclusive of braces), types only.
    pub body: Range<usize>,
}

impl Member {
    pub fn signature(&self) -> String {
        format!("{}({})", self.name, self.params.join(","))
    }
}

fn matching(toks: &[Tok], open: usize, o: &str, c: &str) -> usize {
    let mut depth = 0;
    for (k, t) in toks.iter().enumerate().skip(open) {
        if t.is(o) {
            depth += 1;
        } else if t.is(c) {
            depth -= 1;
            if depth == 0 {
                return k;
            }
        }
    }
    toks.len() - 1
}

const TYPE_KEYWORDS: [&str; 4] = ["class", "interface", "enum", "record"];

/// Members at the top level of `range` (a file, or a type body).
pub fn members(toks: &[Tok], range: Range<usize>, is_enum: bool) -> Vec<Member> {
    let mut out = Vec::new();
    let mut i = range.start;
    if is_enum {
        // Skip the constant list up to the first top-level `;`.
        while i < range.end && !toks[i].is(";") {
            i = if toks[i].is("{") || toks[i].is("(") {
                let (o, c) = if toks[i].is("{") {
                    ("{", "}")
                } else {
                    ("(", ")")
                };
                matching(toks, i, o, c) + 1
            } else {
                i + 1
            };
        }
        i += 1;
    }
    while i < range.end {
        let start = i;
        let mut j = i;
        let mut assign_at = None;
        loop {
            if j >= range.end {
                i = range.end;
                break;
            }
            let t = toks[j];
            if t.is("(") {
                j = matching(toks, j, "(", ")") + 1;
            } else if t.is("=") {
                assign_at.get_or_insert(j);
                j += 1;
            } else if t.is(";") {
                // Initialized field; bare fields, abstract methods, imports have nothing to hash.
                if let Some(k) = assign_at.filter(|&k| k > start) {
                    out.push(Member {
                        kind: MemberKind::Field,
                        name: toks[k - 1].text.to_string(),
                        params: Vec::new(),
                        tokens: start..j + 1,
                        body: 0..0,
                    });
                }
                i = j + 1;
                break;
            } else if t.is("{") {
                let end = matching(toks, j, "{", "}");
                if assign_at.is_some() {
                    j = end + 1;
                    continue;
                }
                out.push(classify(toks, start..end + 1, j));
                i = end + 1;
                break;
            } else {
                j += 1;
            }
        }
    }
    out
}

fn classify(toks: &[Tok], span: Range<usize>, open: usize) -> Member {
    let head = span.start..open;
    let mut m = Member {
        kind: MemberKind::Other,
        name: String::new(),
        params: Vec::new(),
        tokens: span.clone(),
        body: open + 1..span.end - 1,
    };
    if let Some(k) = head.clone().find(|&k| {
        TYPE_KEYWORDS.contains(&toks[k].text)
            && toks[k].kind == Kind::Ident
            && (k == 0 || !toks[k - 1].is("@"))
    }) {
        m.kind = MemberKind::Type;
        m.name = toks[k + 1].text.to_string();
        return m;
    }
    let mut k = head.start;
    while k < head.end {
        if toks[k].is("(") {
            // Walk back over `a.b.Name`; an `@` before it means this is an annotation.
            let mut q = k - 1;
            while q >= 2 && toks[q - 1].is(".") {
                q -= 2;
            }
            let close = matching(toks, k, "(", ")");
            if q > 0 && toks[q - 1].is("@") {
                k = close + 1;
                continue;
            }
            m.kind = MemberKind::Method;
            m.name = toks[k - 1].text.to_string();
            m.params = params(&toks[k + 1..close]);
            break;
        }
        k += 1;
    }
    m
}

fn params(toks: &[Tok]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut angle = 0;
    let mut i = 0;
    while i <= toks.len() {
        let t = toks.get(i);
        if t.is_none_or(|t| t.is(",") && angle == 0) {
            if !cur.is_empty() {
                cur.pop(); // parameter name
                let ty = cur.concat();
                let (base, varargs) = ty
                    .strip_suffix("...")
                    .map_or((ty.as_str(), ""), |b| (b, "..."));
                out.push(format!(
                    "{}{varargs}",
                    base.rsplit('.').next().unwrap_or(base)
                ));
            }
            cur.clear();
            i += 1;
            continue;
        }
        let t = toks[i];
        if t.is("@") {
            i += 2;
            while i + 1 < toks.len() && toks[i].is(".") {
                i += 2;
            }
            if toks.get(i).is_some_and(|t| t.is("(")) {
                i = matching(toks, i, "(", ")") + 1;
            }
            continue;
        }
        if t.is("<") {
            angle += 1;
        } else if t.is(">") {
            angle -= 1;
        } else if angle == 0 && !t.is("final") {
            cur.push(t.text);
        }
        i += 1;
    }
    out
}

/// Comment-free tokens plus the source they point into.
pub struct Parsed<'a> {
    pub src: &'a str,
    pub toks: Vec<Tok<'a>>,
}

impl<'a> Parsed<'a> {
    pub fn new(src: &'a str) -> Self {
        Parsed {
            src,
            toks: tokenize(src)
                .into_iter()
                .filter(|t| t.kind != Kind::Comment)
                .collect(),
        }
    }

    pub fn text(&self, r: &Range<usize>) -> &'a str {
        let last = self.toks[r.end - 1];
        &self.src[self.toks[r.start].start..last.start + last.text.len()]
    }

    /// Nested type path inside this file, e.g. `["ChunkMap", "TrackedEntity"]`.
    pub fn find_type(&self, path: &[&str]) -> Option<Member> {
        let mut range = 0..self.toks.len();
        let mut found = None;
        let mut is_enum = false;
        for name in path {
            let m = members(&self.toks, range, is_enum)
                .into_iter()
                .find(|m| m.kind == MemberKind::Type && m.name == *name)?;
            is_enum = self.toks[m.tokens.clone()].iter().any(|t| t.is("enum"));
            range = m.body.clone();
            found = Some(m);
        }
        found
    }

    pub fn methods(&self, ty: &Member) -> Vec<Member> {
        let is_enum = self.toks[ty.tokens.start..ty.body.start]
            .iter()
            .any(|t| t.is("enum"));
        members(&self.toks, ty.body.clone(), is_enum)
            .into_iter()
            .filter(|m| m.kind == MemberKind::Method)
            .collect()
    }

    /// Initialized fields of `ty`.
    pub fn fields(&self, ty: &Member) -> Vec<Member> {
        let is_enum = self.toks[ty.tokens.start..ty.body.start]
            .iter()
            .any(|t| t.is("enum"));
        members(&self.toks, ty.body.clone(), is_enum)
            .into_iter()
            .filter(|m| m.kind == MemberKind::Field)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic fragments written for these tests; not vanilla code.
    const SRC: &str = r#"
package a.b;

import java.util.List;

/** Doc. */
public class Widget<T> extends Base {
   private static final int LIMIT = 3; // trailing
   private final Runnable r = new Runnable() { public void run() { } };
   static { init(); }

   public Widget(final int size) { super(size); }

   @Override
   @Deprecated(since = "1")
   public <K> List<K> spin(final @Nullable java.util.Map<K, T> m, final int... rest) throws Exception {
      String s = "}{ // not a comment";
      char c = '}';
      return null;
   }

   void spin(int a) { }

   public enum Mode { A(1) { void f() {} }, B(2); Mode(int x) {} int g() { return 0; } }

   interface Sink { void put(int x); default void flush() { } }
}
"#;

    #[test]
    fn normalize_drops_comments_and_whitespace() {
        let a = "int x = 1; // one\n/* block */ return   x;";
        let b = "int x=1;\n\n return x ;";
        assert_eq!(normalize(a), normalize(b));
        assert_eq!(normalize(a), "int x = 1 ; return x ;");
        assert_ne!(normalize("return x;"), normalize("return y;"));
    }

    #[test]
    fn normalize_keeps_literals_verbatim() {
        assert_eq!(normalize(r#"s = "a  // b";"#), r#"s = "a  // b" ;"#);
        assert_eq!(normalize(r#"c = '\'';"#), r#"c = '\'' ;"#);
        assert_eq!(
            normalize("t = \"\"\"\n  x /* y */\n  \"\"\";"),
            "t = \"\"\"\n  x /* y */\n  \"\"\" ;"
        );
        assert_eq!(normalize("x = 1.5e-3f + 0x1F;"), "x = 1.5e-3f + 0x1F ;");
    }

    #[test]
    fn vineflower_locals_are_canonical() {
        let a = "int var3 = var1; var3 += var1; return var7;";
        let b = "int var9 = var2; var9 += var2; return var4;";
        assert_eq!(normalize(a), normalize(b));
        assert_eq!(
            normalize(a),
            "int var#0 = var#1 ; var#0 + = var#1 ; return var#2 ;"
        );
        // Swapping roles changes the hash.
        assert_ne!(hash(a), hash("int var1 = var3; var3 += var1; return var7;"));
        // `variable` and `var` are not vineflower locals.
        assert_eq!(normalize("variable var"), "variable var");
    }

    #[test]
    fn hash_is_8_hex() {
        let h = hash("return 1;");
        assert_eq!(h.len(), 8);
        assert!(h.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(h, hash("return   1 ; // x"));
    }

    #[test]
    fn finds_types_and_methods() {
        let p = Parsed::new(SRC);
        let w = p.find_type(&["Widget"]).unwrap();
        let sigs: Vec<String> = p.methods(&w).iter().map(Member::signature).collect();
        assert_eq!(sigs, ["Widget(int)", "spin(Map,int...)", "spin(int)"]);
        let spin = &p.methods(&w)[1];
        let text = p.text(&spin.tokens);
        assert!(text.starts_with("@Override"), "{text}");
        assert!(text.ends_with("return null;\n   }"), "{text}");

        let mode = p.find_type(&["Widget", "Mode"]).unwrap();
        let sigs: Vec<String> = p.methods(&mode).iter().map(Member::signature).collect();
        assert_eq!(sigs, ["Mode(int)", "g()"]);

        let sink = p.find_type(&["Widget", "Sink"]).unwrap();
        let sigs: Vec<String> = p.methods(&sink).iter().map(Member::signature).collect();
        assert_eq!(sigs, ["flush()"]);
        assert!(p.find_type(&["Widget", "Nope"]).is_none());
    }
}
