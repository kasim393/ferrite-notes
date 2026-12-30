//! Colours for code blocks in the preview. Not a real parser: it finds comments, strings,
//! numbers, keywords and names, which is enough to make code easy to read. Code without a
//! known language stays plain, as on GitHub.

use std::ops::Range;

use crate::doc::Ink;

#[derive(Default)]
struct Lang {
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Quotes that may run over several lines.
    long: &'static [&'static str],
    words: &'static str,
    /// `key:` or `key =` at the start of a line is a name.
    keys: bool,
    any_case: bool,
    /// Names may have a `-` inside: `font-size`, `apt-get`, `ForEach-Object`.
    dashes: bool,
}

const SLASHES: &[&str] = &["//"];
const HASH: &[&str] = &["#"];
const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));

const JS: &str = "async await break case catch class const continue debugger default delete do else export \
    extends false finally for from function get if import in instanceof let new null of return set static \
    super switch this throw true try typeof undefined var void while yield";
const TS: &str = "abstract any as async await boolean break case catch class const continue declare default \
    delete do else enum export extends false finally for from function get if implements import in infer \
    instanceof interface is keyof let namespace never new null number object of private protected public \
    readonly return satisfies set static string super switch this throw true try type typeof undefined \
    unknown var void while yield";
const RUST: &str = "as async await bool break char const continue crate dyn else enum extern f32 f64 false fn \
    for i16 i32 i64 i8 if impl in isize let loop match mod move mut pub ref return self Self static str \
    struct super trait true type u16 u32 u64 u8 unsafe use usize where while";
const PYTHON: &str = "and as assert async await break case class continue def del elif else except False finally \
    for from global if import in is lambda match None nonlocal not or pass raise return self True try while \
    with yield";
const GO: &str = "any bool break byte case chan const continue default defer else error fallthrough false float64 \
    for func go goto if import int int64 interface map nil package range return rune select string struct \
    switch true type uint var";
const C: &str = "auto bool break case catch char class const constexpr continue default delete do double else enum \
    explicit extern false final float for friend goto if inline int long namespace new noexcept NULL nullptr \
    operator override private protected public return short signed sizeof static struct switch template this \
    throw true try typedef typename union unsigned using virtual void volatile while";
const JAVA: &str = "abstract as async await base bool boolean break byte case catch char class const continue data \
    decimal default do double else enum event extends extension false final finally float for foreach fun func \
    get guard if implements import in init instanceof int interface internal is let long namespace new nil null \
    object open out override package private protected public readonly record return sealed set short static \
    string struct super suspend switch this throw throws true try typeof using val var virtual void volatile \
    when where while yield";
const PHP: &str = "abstract array as break case catch class const continue declare default do echo else elseif \
    enum extends false final finally fn for foreach function if implements include instanceof interface match \
    namespace new null private protected public readonly require require_once return static switch this throw \
    trait true try use var while yield";
const RUBY: &str = "alias and begin break case class def do else elsif end ensure false for if in module next nil \
    not or raise redo require rescue retry return self super then true undef unless until when while yield";
const SHELL: &str = "case do done elif else esac exit export fi for function if in local readonly return select \
    set shift source then unset until while";
const POWERSHELL: &str = "begin break catch class continue do else elseif end exit filter finally for foreach \
    function if in param process return switch throw trap try until while";
const SQL: &str = "add all alter and as asc begin between by case check column commit constraint create cross \
    database default delete desc distinct drop else end exists false foreign from full group having if in index \
    inner insert into is join key left like limit not null offset on or order outer primary references right \
    rollback select set table then transaction trigger true union unique update using values view when where with";
const LUA: &str = "and break do else elseif end false for function goto if in local nil not or repeat return then \
    true until while";
const CSS: &str = "@charset @container @font-face @import @include @keyframes @layer @media @mixin @supports @use \
    important";
const DOCKER: &str = "add arg as cmd copy entrypoint env expose from healthcheck label run shell user volume workdir";

fn lang(name: &str) -> Option<Lang> {
    let c_like = |words, quotes| Lang { line: SLASHES, block: C_BLOCK, quotes, words, ..Default::default() };
    let hash = |words| Lang { line: HASH, quotes: "\"'", words, ..Default::default() };
    Some(match name {
        "js" | "javascript" | "jsx" | "mjs" | "cjs" => Lang { long: &["`"], ..c_like(JS, "\"'") },
        "ts" | "typescript" | "tsx" => Lang { long: &["`"], ..c_like(TS, "\"'") },
        "rust" | "rs" => c_like(RUST, "\""),
        "go" | "golang" => Lang { long: &["`"], ..c_like(GO, "\"'") },
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "objc" | "arduino" => c_like(C, "\"'"),
        "java" | "kotlin" | "kt" | "cs" | "c#" | "csharp" | "swift" | "dart" | "scala" | "groovy" => {
            Lang { long: &["\"\"\""], ..c_like(JAVA, "\"'") }
        }
        "php" => Lang { line: &["//", "#"], ..c_like(PHP, "\"'") },
        "css" | "scss" | "less" => Lang { line: if name == "css" { &[] } else { SLASHES }, dashes: true, ..c_like(CSS, "\"'") },
        "json" | "jsonc" | "json5" => Lang { keys: true, ..c_like("true false null", "\"'") },
        "py" | "python" | "python3" => Lang { long: &["\"\"\"", "'''"], ..hash(PYTHON) },
        "rb" | "ruby" => hash(RUBY),
        "sh" | "bash" | "zsh" | "shell" | "console" => Lang { dashes: true, ..hash(SHELL) },
        "ps1" | "powershell" | "pwsh" => Lang { block: Some(("<#", "#>")), any_case: true, dashes: true, ..hash(POWERSHELL) },
        "yaml" | "yml" | "toml" | "ini" | "conf" | "properties" | "env" => {
            Lang { keys: true, ..hash("true false null yes no on off") }
        }
        "dockerfile" | "docker" => Lang { any_case: true, ..hash(DOCKER) },
        "make" | "makefile" => hash("define else endef endif ifdef ifeq ifndef ifneq include"),
        "sql" | "sqlite" | "postgres" | "postgresql" | "mysql" => {
            Lang { line: &["--"], block: C_BLOCK, quotes: "\"'", words: SQL, any_case: true, ..Default::default() }
        }
        "lua" => Lang { line: &["--"], block: Some(("--[[", "]]")), quotes: "\"'", words: LUA, ..Default::default() },
        _ => return None,
    })
}

/// The language that `info`, the text after the opening ```` ``` ````, starts with.
pub fn language(info: &str) -> String {
    info.split([' ', ',', '{', '\t']).find(|s| !s.is_empty()).unwrap_or("").to_lowercase()
}

/// The coloured parts of `text`, in order. `info` is what follows the opening ```` ``` ````.
pub fn colours(info: &str, text: &str) -> Vec<(Range<usize>, Ink)> {
    let name = language(info);
    if ["html", "xml", "svg", "vue", "svelte"].contains(&name.as_str()) {
        return markup(text);
    }
    let Some(lang) = lang(&name) else { return Vec::new() };
    let is_word = |w: &str| {
        lang.words.split_whitespace().any(|k| if lang.any_case { k.eq_ignore_ascii_case(w) } else { k == w })
    };
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        let before = text[..i].chars().last();
        let line_start = || text[..i].rsplit('\n').next().is_none_or(|l| l.trim_start_matches([' ', '-', '\t']).is_empty());
        let (len, ink) = if let Some((open, close)) = lang.block.filter(|b| rest.starts_with(b.0)) {
            (rest[open.len()..].find(close).map_or(rest.len(), |n| n + open.len() + close.len()), Some(Ink::Muted))
        } else if lang.line.iter().any(|l| {
            // `$#` and `a#b` aren't comments.
            rest.starts_with(l) && (*l != "#" || before.is_none_or(char::is_whitespace))
        }) {
            (rest.find('\n').unwrap_or(rest.len()), Some(Ink::Muted))
        } else if let Some(q) = lang.long.iter().find(|q| rest.starts_with(**q)) {
            (closed(rest, q, true).unwrap_or(rest.len()), Some(Ink::Str))
        } else if let Some(n) = lang.quotes.contains(c).then(|| closed(rest, &rest[..1], false)).flatten() {
            let key = lang.keys && rest[n..].trim_start().starts_with(':');
            (n, Some(if key { Ink::Name } else { Ink::Str }))
        } else if let Some(n) = (name == "rust" || name == "rs").then(|| rust_char(rest)).flatten() {
            (n, Some(Ink::Str))
        } else if c.is_ascii_digit() {
            let mut n = rest.find(|c: char| !c.is_alphanumeric() && !"_.".contains(c)).unwrap_or(rest.len());
            n = rest[..n].find("..").unwrap_or(n); // A range: 0..10.
            (rest[..n].trim_end_matches('.').len(), Some(Ink::Number))
        } else if c.is_alphabetic() || "_$@".contains(c) {
            let inside = |c: char| c.is_alphanumeric() || c == '_' || (c == '-' && lang.dashes);
            let n = c.len_utf8();
            let n = rest[n..].find(|c: char| !inside(c)).map_or(rest.len(), |e| e + n);
            let (word, next) = rest.split_at(n);
            let key = lang.keys && line_start() && next.trim_start_matches([' ', '-', '.']).starts_with([':', '=']);
            let ink = if key {
                Some(Ink::Name)
            } else if is_word(word) && before != Some('.') {
                Some(Ink::Keyword)
            } else {
                next.starts_with('(').then_some(Ink::Name)
            };
            (n, ink)
        } else {
            (c.len_utf8(), None)
        };
        if let Some(ink) = ink {
            out.push((i..i + len, ink));
        }
        i += len;
    }
    out
}

/// The length of the string at the start of `s`, quotes included. `None` if it doesn't end
/// (on its line, unless it is `long`): then it's probably an apostrophe.
fn closed(s: &str, quote: &str, long: bool) -> Option<usize> {
    let mut i = quote.len();
    while let Some(c) = s[i..].chars().next() {
        if s[i..].starts_with(quote) {
            return Some(i + quote.len());
        }
        if c == '\n' && !long {
            return None;
        }
        i += c.len_utf8();
        if c == '\\' {
            i += s[i..].chars().next().map_or(0, char::len_utf8);
        }
    }
    None
}

/// `'x'` or `'\n'`, but not a lifetime such as `'a`.
fn rust_char(s: &str) -> Option<usize> {
    let inner = s.strip_prefix('\'')?;
    let first = inner.chars().next()?;
    if first == '\\' {
        return closed(s, "'", false);
    }
    inner[first.len_utf8()..].starts_with('\'').then(|| first.len_utf8() + 2)
}

/// HTML and XML: tag names, attributes and their values, comments.
fn markup(text: &str) -> Vec<(Range<usize>, Ink)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(start) = text[i..].find('<').map(|n| n + i) {
        let rest = &text[start..];
        if rest.starts_with("<!--") {
            i = start + rest.find("-->").map_or(rest.len(), |n| n + 3);
            out.push((start..i, Ink::Muted));
            continue;
        }
        i = start + 1 + usize::from(rest.starts_with("</"));
        let name = |s: &str| s.find(|c: char| !c.is_alphanumeric() && !"-_:!?.@".contains(c)).unwrap_or(s.len());
        let n = name(&text[i..]);
        if n == 0 {
            continue; // Just a "less than".
        }
        out.push((i..i + n, Ink::Keyword));
        i += n;
        while let Some(c) = text[i..].chars().next().filter(|c| *c != '>') {
            let n = if "\"'".contains(c) {
                let n = closed(&text[i..], &text[i..i + 1], true).unwrap_or(text.len() - i);
                out.push((i..i + n, Ink::Str));
                n
            } else {
                let n = name(&text[i..]);
                if n > 0 {
                    out.push((i..i + n, Ink::Name));
                }
                n.max(c.len_utf8())
            };
            i += n;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ink::*;

    fn shown<'a>(info: &str, text: &'a str) -> Vec<(&'a str, Ink)> {
        colours(info, text).into_iter().map(|(r, ink)| (&text[r], ink)).collect()
    }

    #[test]
    fn colours_the_example_from_the_guide() {
        let js = "const foo = function (bar) {\n  return bar++; // é\n};\nconsole.log(foo(5), `a\nb`, 'x\\'y');";
        assert_eq!(shown("js", js), [
            ("const", Keyword), ("function", Keyword), ("return", Keyword), ("// é", Muted), ("log", Name),
            ("foo", Name), ("5", Number), ("`a\nb`", Str), ("'x\\'y'", Str),
        ]);
    }

    #[test]
    fn knows_each_languages_oddities() {
        assert_eq!(shown("rust,ignore", "&'a str 'x' 0..10"), [
            ("str", Keyword), ("'x'", Str), ("0", Number), ("10", Number),
        ]);
        assert_eq!(shown("sh", "echo $# it's # end"), [("# end", Muted)]);
        assert_eq!(shown("ps1", "x | ForEach-Object { if (1) {} }"), [("if", Keyword), ("1", Number)]);
        assert_eq!(shown("json", "{\"a\": \"b\", \"c\": true}"), [
            ("\"a\"", Name), ("\"b\"", Str), ("\"c\"", Name), ("true", Keyword),
        ]);
        assert_eq!(shown("yaml", "- name: x: 1"), [("name", Name), ("1", Number)]);
        assert_eq!(shown("SQL", "SELECT a -- b"), [("SELECT", Keyword), ("-- b", Muted)]);
        assert_eq!(shown("html", "<a href=\"x\">1 < 2</a><!-- é -->"), [
            ("a", Keyword), ("href", Name), ("\"x\"", Str), ("a", Keyword), ("<!-- é -->", Muted),
        ]);
        assert_eq!(shown("", "const a"), []);
        assert_eq!(shown("mermaid", "graph TD"), []);
    }

    #[test]
    fn never_splits_letters_or_loops() {
        for info in ["js", "rust", "python", "sh", "html", "sql", "css", "yaml", "lua", "json"] {
            for text in ["é'ü\"ñ`日本", "'", "\"\\", "/*", "<", "<é a='", "--[[", "\"\"\"é", "5é.", "@é-", "'\\", "$"] {
                let mut end = 0;
                for (r, _) in colours(info, text) {
                    assert!(r.start >= end && !text[r.clone()].is_empty(), "{info} {text}");
                    end = r.end;
                }
            }
        }
    }
}
