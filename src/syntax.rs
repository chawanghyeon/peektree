//! tree-sitter로 문법을 읽어 글자마다 종류를 정한다.

use crate::text::{Scopes, Text, Tok};
use std::collections::HashSet;
use std::sync::OnceLock;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

/// 이보다 큰 파일은 색 없이 보여 준다
const MAX: usize = 3 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Lang {
    Python,
    C,
    Rust,
    JavaScript,
    TypeScript,
    Tsx,
    Json,
    Toml,
    Yaml,
    Bash,
    Html,
    Css,
    GdScript,
    Markdown,
}

const COUNT: usize = Lang::Markdown as usize + 1;

pub fn lang(path: &str, first: &str) -> Option<Lang> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map_or("", |x| x.1).to_ascii_lowercase();
    Some(match ext.as_str() {
        // .fixed는 Ruff의 시험 자료처럼 고친 뒤의 Python 코드다
        "py" | "pyi" | "pyw" | "fixed" => Lang::Python,
        "c" | "h" | "cc" | "cpp" | "hpp" | "cxx" => Lang::C,
        "rs" => Lang::Rust,
        "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
        "ts" | "mts" | "cts" => Lang::TypeScript,
        "tsx" => Lang::Tsx,
        "json" | "jsonc" | "ipynb" | "webmanifest" => Lang::Json,
        "toml" => Lang::Toml,
        "lock" if matches!(name, "uv.lock" | "Cargo.lock" | "poetry.lock") => Lang::Toml,
        "yaml" | "yml" => Lang::Yaml,
        "sh" | "bash" | "zsh" => Lang::Bash,
        "html" | "htm" | "svg" | "xml" => Lang::Html,
        "css" | "scss" => Lang::Css,
        "gd" => Lang::GdScript,
        "md" | "markdown" => Lang::Markdown,
        _ if first.starts_with("#!") => {
            if first.contains("python") {
                Lang::Python
            } else if first.contains("sh") {
                Lang::Bash
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

const PYTHON: &str = r##"
(identifier) @variable
(attribute attribute: (identifier) @variable)
((identifier) @type (#match? @type "^_*[A-Z][A-Za-z0-9_]*[a-z]"))
((identifier) @constant (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))
(call function: (identifier) @call)
(call function: (attribute attribute: (identifier) @call))
(type (identifier) @type)
(type (subscript (identifier) @type))
(type (attribute attribute: (identifier) @type))
(type (generic_type (identifier) @type))
(import_statement name: (dotted_name (identifier) @type))
(import_statement name: (aliased_import name: (dotted_name (identifier) @type)))
(import_from_statement module_name: (dotted_name (identifier) @type))
(import_from_statement module_name: (relative_import (dotted_name (identifier) @type)))
(function_definition name: (identifier) @function)
(class_definition name: (identifier) @type)
(decorator "@" @function)
(decorator (identifier) @function)
(decorator (attribute attribute: (identifier) @function))
(decorator (call function: (identifier) @function))
(decorator (call function: (attribute attribute: (identifier) @function)))
((identifier) @self (#any-of? @self "self" "cls"))
[(true) (false) (none)] @constant.builtin
[(integer) (float)] @number
(comment) @comment
(string) @string
(escape_sequence) @escape
(interpolation) @embedded
(interpolation "{" @constant.builtin "}" @constant.builtin)
[
  "and" "as" "assert" "async" "await" "break" "class" "continue" "def" "del" "elif" "else" "except" "finally"
  "for" "from" "global" "if" "import" "in" "is" "lambda" "nonlocal" "not" "or" "pass" "raise" "return" "try"
  "while" "with" "yield" "match" "case" "type" "is not" "not in"
] @keyword
"##;

const GDSCRIPT: &str = r##"
[(identifier) (name)] @variable
((identifier) @type (#match? @type "^[A-Z][A-Za-z0-9]*[a-z]"))
((name) @type (#match? @type "^[A-Z][A-Za-z0-9]*[a-z]"))
([(identifier) (name)] @constant (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))
(type (identifier) @type)
(call (identifier) @function)
(attribute_call (identifier) @function)
(function_definition name: (name) @function)
(annotation "@" @function (identifier) @function)
((identifier) @constant.builtin (#eq? @constant.builtin "self"))
[(integer) (float)] @number
[(string) (string_name) (node_path) (get_node)] @string
(escape_sequence) @escape
(comment) @comment
[(true) (false) (null) (static_keyword)] @constant.builtin
["and" "as" "await" "break" "class" "class_name" "const" "continue" "elif" "else" "enum" "extends" "for" "func" "if" "in" "is"
 "match" "not" "or" "return" "signal" "var" "when" "while"] @keyword
[(pass_statement) (break_statement) (continue_statement)] @keyword
"##;

/// `import`, `if`, `return`처럼 흐름을 바꾸는 말. 나머지 키워드와 색이 다르다.
const CONTROL: &[&str] = &[
    "import", "from", "as", "if", "elif", "else", "for", "while", "with", "return", "yield", "raise", "try", "except",
    "finally", "pass", "break", "continue", "del", "assert", "match", "case", "await", "do", "switch", "goto",
    "default", "loop", "use", "mod", "throw", "catch", "export", "then", "fi", "done", "esac", "in",
];

const BUILTIN: &[&str] = &[
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "breakpoint",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "compile",
    "complex",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "eval",
    "exec",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "globals",
    "hasattr",
    "hash",
    "help",
    "hex",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "locals",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
];

const BUILTIN_TYPE: &[&str] = &[
    "bool",
    "bytearray",
    "bytes",
    "complex",
    "dict",
    "float",
    "frozenset",
    "int",
    "list",
    "object",
    "set",
    "str",
    "tuple",
    "type",
];

struct Grammar {
    lang: Language,
    query: Query,
    names: Vec<Kind>,
}

#[derive(Clone, Copy)]
enum Kind {
    Tok(Tok),
    Keyword,
    /// Python에서 부르는 이름. 내장 함수, 클래스, 함수로 나뉜다
    Call,
    PyVariable,
    Skip,
}

fn kind(name: &str, py: bool) -> Kind {
    let t = match name {
        "call" => return Kind::Call,
        "self" => Tok::Myself,
        "variable" if py => return Kind::PyVariable,
        "constant.builtin" | "variable.builtin" | "boolean" => Tok::Keyword,
        "function.builtin" => Tok::Builtin,
        "string.special.key" => Tok::Variable,
        "variable.parameter" => Tok::Parameter,
        "text.title" => Tok::Title,
        "text.literal" | "text.uri" | "text.reference" => Tok::String,
        "string.escape" => Tok::Escape,
        "embedded" => Tok::Plain,
        "punctuation.special" => Tok::Keyword,
        _ => match name.split('.').next().unwrap_or("") {
            "keyword" | "conditional" | "repeat" | "include" | "exception" => return Kind::Keyword,
            "function" | "method" => Tok::Function,
            "type" | "constructor" | "module" | "namespace" => Tok::Type,
            "constant" => Tok::Constant,
            "number" | "float" => Tok::Number,
            "string" | "character" => Tok::String,
            "escape" => Tok::Escape,
            "comment" => Tok::Comment,
            "property" | "variable" | "attribute" | "field" | "label" => Tok::Variable,
            "tag" => Tok::Keyword,
            _ => return Kind::Skip,
        },
    };
    Kind::Tok(t)
}

fn grammar(l: Lang) -> Option<&'static Grammar> {
    static ALL: [OnceLock<Option<Grammar>>; COUNT] = [const { OnceLock::new() }; COUNT];
    ALL[l as usize]
        .get_or_init(|| {
            let js = tree_sitter_javascript::HIGHLIGHT_QUERY;
            let ts = tree_sitter_typescript::HIGHLIGHTS_QUERY;
            let (lang, src): (Language, String) = match l {
                Lang::Python => (tree_sitter_python::LANGUAGE.into(), PYTHON.into()),
                Lang::C => (tree_sitter_c::LANGUAGE.into(), tree_sitter_c::HIGHLIGHT_QUERY.into()),
                Lang::Rust => (tree_sitter_rust::LANGUAGE.into(), tree_sitter_rust::HIGHLIGHTS_QUERY.into()),
                Lang::JavaScript => (
                    tree_sitter_javascript::LANGUAGE.into(),
                    [js, tree_sitter_javascript::JSX_HIGHLIGHT_QUERY].join("\n"),
                ),
                Lang::TypeScript => (tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), [js, ts].join("\n")),
                Lang::Tsx => (
                    tree_sitter_typescript::LANGUAGE_TSX.into(),
                    [js, tree_sitter_javascript::JSX_HIGHLIGHT_QUERY, ts].join("\n"),
                ),
                // 이 규칙은 앞선 것이 이기게 쓰여 있어 이름 규칙을 뒤에 다시 둔다
                Lang::Json => (
                    tree_sitter_json::LANGUAGE.into(),
                    [tree_sitter_json::HIGHLIGHTS_QUERY, "(pair key: (_) @string.special.key)"].join("\n"),
                ),
                Lang::Toml => (
                    tree_sitter_toml_ng::LANGUAGE.into(),
                    [tree_sitter_toml_ng::HIGHLIGHTS_QUERY, "(pair [(bare_key) (dotted_key)] @property)"].join("\n"),
                ),
                Lang::Yaml => (tree_sitter_yaml::LANGUAGE.into(), tree_sitter_yaml::HIGHLIGHTS_QUERY.into()),
                Lang::Bash => (tree_sitter_bash::LANGUAGE.into(), tree_sitter_bash::HIGHLIGHT_QUERY.into()),
                Lang::Html => (tree_sitter_html::LANGUAGE.into(), tree_sitter_html::HIGHLIGHTS_QUERY.into()),
                Lang::Css => (tree_sitter_css::LANGUAGE.into(), tree_sitter_css::HIGHLIGHTS_QUERY.into()),
                Lang::GdScript => (tree_sitter_gdscript::LANGUAGE.into(), GDSCRIPT.into()),
                Lang::Markdown => (tree_sitter_md::LANGUAGE.into(), tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.into()),
            };
            let query = Query::new(&lang, &src).ok()?;
            let names = query.capture_names().iter().map(|n| kind(n, l == Lang::Python)).collect();
            Some(Grammar { lang, query, names })
        })
        .as_ref()
}

/// 글자에 문법 색을 입힌다
pub fn highlight(path: &str, src: String) -> Text {
    let first = src.lines().next().unwrap_or("");
    let g = lang(path, first).filter(|_| src.len() <= MAX).and_then(|l| Some((l, grammar(l)?)));
    let read = g.and_then(|(l, g)| read(l, g, &src));
    let mut t = Text::new(src);
    if let Some((toks, scopes)) = read {
        t.paint(&toks);
        t.scopes = scopes;
    }
    t
}

fn read(l: Lang, g: &Grammar, src: &str) -> Option<(Vec<Tok>, Scopes)> {
    let mut p = Parser::new();
    p.set_language(&g.lang).ok()?;
    let tree = p.parse(src, None)?;
    let mut marks: Vec<(u32, u32, u32, Tok)> = vec![];
    let mut cur = QueryCursor::new();
    let mut it = cur.matches(&g.query, tree.root_node(), src.as_bytes());
    while let Some(m) = it.next() {
        for c in m.captures() {
            let r = c.node.byte_range();
            let w = &src[r.clone()];
            let tok = match g.names[c.index as usize] {
                Kind::Tok(t) => t,
                Kind::Keyword if CONTROL.contains(&w) => Tok::Control,
                Kind::Keyword => Tok::Keyword,
                Kind::Call if BUILTIN.contains(&w) => Tok::Builtin,
                Kind::Call if title(w) => Tok::Type,
                Kind::Call => Tok::Function,
                Kind::PyVariable if BUILTIN_TYPE.contains(&w) => Tok::Type,
                Kind::PyVariable => Tok::Variable,
                Kind::Skip => continue,
            };
            marks.push((r.start as u32, u32::MAX - r.end as u32, m.pattern_index as u32, tok));
        }
    }
    // 바깥 것부터 칠하고, 같은 자리는 나중 규칙이 이긴다
    marks.sort_unstable_by_key(|m| (m.0, m.1, m.2));
    let mut out = vec![Tok::Plain; src.len()];
    for (s, e, _, t) in marks {
        out[s as usize..(u32::MAX - e) as usize].fill(t);
    }
    if l == Lang::Python {
        parameters(tree.root_node(), src, &mut out);
    }
    if l != Lang::Markdown && l != Lang::Html {
        brackets(src, &mut out);
    }
    Some((out, scopes(tree.root_node())))
}

/// 함수, 클래스, 문서의 제목처럼 이름이 있는 묶음의 첫 줄과 마지막 줄. 바깥 것이 앞에 온다
fn scopes(root: Node) -> Scopes {
    let mut out = vec![];
    let mut c = root.walk();
    loop {
        let n = c.node();
        let named = match n.kind() {
            "function_definition"
            | "class_definition"
            | "function_item"
            | "impl_item"
            | "trait_item"
            | "struct_item"
            | "enum_item"
            | "mod_item"
            | "struct_specifier"
            | "enum_specifier"
            | "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "abstract_class_declaration"
            | "interface_declaration"
            | "method_definition"
            | "table"
            | "table_array_element" => true,
            "variable_declarator" => n.child_by_field_name("value").is_some_and(|v| v.kind() == "arrow_function"),
            // 제목 없이 시작하는 글은 묶음이 아니다
            "section" => n.child(0).is_some_and(|h| h.kind().ends_with("_heading")),
            _ => false,
        };
        let (a, b) = (n.start_position().row, n.end_position());
        let b = if b.column == 0 { b.row.saturating_sub(1) } else { b.row };
        if named && a < b {
            out.push((a as u32, b as u32));
        }
        if a < b && c.goto_first_child() {
            continue;
        }
        while !c.goto_next_sibling() {
            if !c.goto_parent() {
                return out;
            }
        }
    }
}

/// Python 코드의 이 자리가 import 문 안인지
pub fn imported(src: &str, at: usize) -> bool {
    let mut p = Parser::new();
    let tree = p.set_language(&tree_sitter_python::LANGUAGE.into()).ok().and_then(|()| p.parse(src, None));
    let mut n = tree.as_ref().and_then(|t| t.root_node().descendant_for_byte_range(at, at));
    while let Some(x) = n {
        if matches!(x.kind(), "import_statement" | "import_from_statement") {
            return true;
        }
        n = x.parent();
    }
    false
}

/// 대문자로 시작하고 소문자가 있는 이름은 클래스로 본다
fn title(w: &str) -> bool {
    let w = w.trim_start_matches('_');
    w.starts_with(|c: char| c.is_ascii_uppercase()) && w.contains(|c: char| c.is_ascii_lowercase())
}

fn brackets(src: &str, out: &mut [Tok]) {
    const B: [Tok; 3] = [Tok::Bracket0, Tok::Bracket1, Tok::Bracket2];
    let mut depth = 0usize;
    for (b, t) in src.bytes().zip(out) {
        if matches!(*t, Tok::String | Tok::Escape | Tok::Comment | Tok::Keyword) {
            continue;
        }
        match b {
            b'(' | b'[' | b'{' => {
                *t = B[depth % 3];
                depth += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                *t = B[depth % 3];
            }
            _ => {}
        }
    }
}

/// 함수의 매개변수를 선언한 자리와 쓰는 자리에서 모두 매개변수 색으로 칠한다
fn parameters(root: Node, src: &str, out: &mut [Tok]) {
    let mut names: Vec<(usize, HashSet<&str>)> = vec![];
    let mut c = root.walk();
    loop {
        let n = c.node();
        while names.last().is_some_and(|x| n.start_byte() >= x.0) {
            names.pop();
        }
        match n.kind() {
            "function_definition" | "lambda" => {
                if let Some(p) = n.child_by_field_name("parameters") {
                    names.push((n.end_byte(), declared(p, src)));
                }
            }
            "identifier" => {
                let r = n.byte_range();
                let free = matches!(out[r.start], Tok::Variable | Tok::Function | Tok::Type | Tok::Builtin);
                if free && names.iter().any(|x| x.1.contains(&src[r.clone()])) && own(c.field_name(), n) {
                    out[r].fill(Tok::Parameter);
                }
            }
            _ => {}
        }
        if c.goto_first_child() {
            continue;
        }
        while !c.goto_next_sibling() {
            if !c.goto_parent() {
                return;
            }
        }
    }
}

/// `x.name`의 name, `f(name=1)`의 name, `def name`의 name은 매개변수가 아니다
fn own(field: Option<&str>, n: Node) -> bool {
    let p = n.parent().map_or("", |p| p.kind());
    !matches!(
        (field, p),
        (Some("attribute"), _) | (Some("name"), "keyword_argument" | "function_definition" | "class_definition")
    ) && p != "dotted_name"
        && p != "decorator"
}

fn declared<'a>(p: Node, src: &'a str) -> HashSet<&'a str> {
    let mut c = p.walk();
    p.named_children(&mut c)
        .filter_map(|mut n| {
            while n.kind() != "identifier" {
                n = n.child_by_field_name("name").or_else(|| n.named_child(0))?;
            }
            Some(&src[n.byte_range()])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 줄마다, 그 줄이 든 가장 안쪽 함수나 제목이 시작하는 줄
    #[test]
    fn lines_know_what_they_are_in() {
        let of = |path: &str, src: &str| {
            let t = highlight(path, src.into());
            (0..t.len() as u32).map(|l| t.scope(l).map_or(-1, i64::from)).collect::<Vec<_>>()
        };
        assert_eq!(
            of("a.py", "x = 1\n@d\nclass A:\n    y = 1\n    def f():\n        z\n\n    w\nv\n"),
            [-1, -1, -1, 2, 2, 4, 2, 2, -1]
        );
        assert_eq!(of("a.rs", "impl A {\n    fn f() {\n        1\n    }\n}\nfn g() {}\n"), [-1, 0, 1, 1, 0, -1]);
        assert_eq!(of("a.c", "int f(void) {\n  return 1;\n}\n"), [-1, 0, 0]);
        let ts = "export class A {\n  f() {\n    1\n  }\n}\nconst g = () => {\n  2\n}\nfunction h() {\n  3\n}\n";
        for p in ["a.ts", "a.tsx", "a.js"] {
            assert_eq!(of(p, ts), [-1, 0, 1, 1, 0, -1, 5, 5, -1, 8, 8], "{p}");
        }
        assert_eq!(of("a.gd", "func f():\n\tpass\n"), [-1, 0]);
        assert_eq!(of("a.md", "글\n\n# 큰 제목\n글\n\n## 작은 제목\n글\n"), [-1, -1, -1, 2, 2, 2, 5]);
        assert_eq!(of("a.toml", "a = 1\n[b]\nc = 1\n"), [-1, -1, 1]);
        assert_eq!(of("a.zzz", "x\ny\n"), [-1, -1]);
    }

    fn toks(path: &str, src: &str) -> Vec<(String, Tok)> {
        let t = highlight(path, src.into());
        let mut out: Vec<(String, Tok)> = vec![];
        for (i, c) in src.char_indices() {
            let k = t.tok(i);
            match out.last_mut() {
                Some((s, l)) if *l == k && !c.is_whitespace() => s.push(c),
                _ if c.is_whitespace() => out.push((String::new(), Tok::Plain)),
                _ => out.push((c.into(), k)),
            }
        }
        out.retain(|x| !x.0.is_empty());
        out
    }

    fn has(path: &str, src: &str, want: &[(&str, Tok)]) {
        let got = toks(path, src);
        for (w, k) in want {
            assert!(got.iter().any(|(s, t)| s == w && t == k), "{w} {k:?}이 없음: {got:?}");
        }
    }

    #[test]
    fn every_language_is_usable() {
        for i in 0..COUNT {
            let l = [
                Lang::Python,
                Lang::C,
                Lang::Rust,
                Lang::JavaScript,
                Lang::TypeScript,
                Lang::Tsx,
                Lang::Json,
                Lang::Toml,
                Lang::Yaml,
                Lang::Bash,
                Lang::Html,
                Lang::Css,
                Lang::GdScript,
                Lang::Markdown,
            ][i];
            assert_eq!(l as usize, i);
            assert!(grammar(l).is_some(), "{l:?} 규칙을 읽지 못함");
        }
    }

    #[test]
    fn python_is_painted_like_the_editor() {
        let src = "from os import path\nMAX_N = 3  # 최대\n@wraps\nclass Box(Base):\n    def put(self, item: int, *rest) -> None:\n        \
                   if item is None:\n            return len(f\"a{item}\\n\")\n        self.save(item=item.item)\n";
        has(
            "a.py",
            src,
            &[
                ("from", Tok::Control),
                ("os", Tok::Type),
                ("MAX_N", Tok::Constant),
                ("3", Tok::Number),
                ("최대", Tok::Comment),
                ("@wraps", Tok::Function),
                ("class", Tok::Keyword),
                ("Box", Tok::Type),
                ("put", Tok::Function),
                ("self", Tok::Myself),
                ("item", Tok::Parameter),
                ("rest", Tok::Parameter),
                ("int", Tok::Type),
                ("None", Tok::Keyword),
                ("if", Tok::Control),
                ("is", Tok::Keyword),
                ("len", Tok::Builtin),
                ("\\n", Tok::Escape),
                ("save", Tok::Function),
            ],
        );
        let t = highlight("a.py", src.into());
        let last = src.rfind("item").unwrap();
        assert_eq!(t.tok(last), Tok::Variable, "속성 이름은 매개변수가 아니다");
        assert_eq!(t.tok(src.rfind("(item=").unwrap() + 1), Tok::Variable, "이름을 붙인 인자는 매개변수가 아니다");
        assert_eq!(t.tok(src.find("(self").unwrap()), Tok::Bracket0);
    }

    #[test]
    fn other_languages_get_their_colors() {
        has(
            "a.rs",
            "pub fn go(n: u32) { return; }",
            &[("fn", Tok::Keyword), ("go", Tok::Function), ("return", Tok::Control)],
        );
        has(
            "a.ts",
            "const a: string = \"x\"; // c",
            &[("const", Tok::Keyword), ("\"x\"", Tok::String), ("//", Tok::Comment)],
        );
        has("a.json", "{\"k\": 1}", &[("\"k\"", Tok::Variable), ("1", Tok::Number)]);
        has("a.toml", "k = \"v\"", &[("k", Tok::Variable), ("\"v\"", Tok::String)]);
        has("a.yaml", "k: v # c", &[("k", Tok::Variable), ("c", Tok::Comment)]);
        has("a.gd", "func go():\n\tpass", &[("func", Tok::Keyword), ("pass", Tok::Control)]);
        has("run", "#!/bin/sh\nif true; then echo hi; fi", &[("if", Tok::Control)]);
        has("a.md", "# 제목\n", &[("제목", Tok::Title)]);
        has("a.c", "int go() { return 1; }", &[("int", Tok::Type), ("go", Tok::Function), ("return", Tok::Control)]);
        has("a.js", "const a = 1;", &[("const", Tok::Keyword), ("1", Tok::Number)]);
        has("a.tsx", "const a = <b>x</b>;", &[("const", Tok::Keyword)]);
        has("a.sh", "if true; then echo hi; fi", &[("if", Tok::Control)]);
        has("a.css", "a { color: red; }", &[("color", Tok::Variable)]);
        has("uv.lock", "k = \"v\"", &[("\"v\"", Tok::String)]);
        has("tool", "#!/usr/bin/env python3\nimport os", &[("import", Tok::Control)]);
        has("tool", "#!/usr/bin/perl\nif x", &[("if", Tok::Plain)]);
    }

    #[test]
    fn import_statements_are_recognized() {
        let s = "from a import (\n    b,\n)\nc = b\n";
        assert!(imported(s, s.find("b,").unwrap()));
        assert!(!imported(s, s.rfind('b').unwrap()));
    }

    #[test]
    fn broken_code_and_unknown_files_do_not_fail() {
        for p in ["a.py", "a.rs", "a.bin", "a.md", "a.html"] {
            highlight(p, "def (((\u{0}한글 \"\"\" {{{ <a".into());
            highlight(p, String::new());
        }
    }
}
