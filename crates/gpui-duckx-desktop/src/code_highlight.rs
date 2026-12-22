//! Lightweight multi-language line syntax highlighter for [`CanvasDocument`](crate::CanvasDocument).
//!
//! Supports 35 languages and aliases matching `duckx-core::CODE_LANGUAGES` and `Manuree/duckx-code`.

use gpui::{Font, TextRun};
use gpui_duckx_primitives::to_hsla;
use gpui_duckx_theme::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Plain,
    Keyword,
    Type,
    String,
    Comment,
    Number,
    Punctuation,
    Tag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Json,
    Toml,
    Yaml,
    Html,
    Css,
    Xml,
    Bash,
    PowerShell,
    C,
    Cpp,
    CSharp,
    Go,
    Java,
    Kotlin,
    Swift,
    Zig,
    Lua,
    Php,
    Ruby,
    Sql,
    Elixir,
    GraphQl,
    Scala,
    Haskell,
    Hcl,
    Make,
    Cmake,
    Dockerfile,
    Wgsl,
    Ini,
    Plain,
}

fn normalize_language(language: &str) -> Lang {
    match language.trim().to_ascii_lowercase().as_str() {
        "rs" | "rust" => Lang::Rust,
        "py" | "pyi" | "python" => Lang::Python,
        "js" | "jsx" | "mjs" | "cjs" | "javascript" => Lang::JavaScript,
        "ts" | "tsx" | "mts" | "cts" | "typescript" => Lang::TypeScript,
        "json" | "jsonc" | "json5" => Lang::Json,
        "toml" => Lang::Toml,
        "yaml" | "yml" => Lang::Yaml,
        "html" | "htm" => Lang::Html,
        "css" | "scss" | "sass" | "less" => Lang::Css,
        "xml" | "xsd" | "plist" | "xsl" => Lang::Xml,
        "bash" | "sh" | "shell" | "zsh" | "fish" => Lang::Bash,
        "powershell" | "ps1" | "psm1" | "psd1" | "pwsh" => Lang::PowerShell,
        "c" | "h" => Lang::C,
        "cpp" | "c++" | "cxx" | "cc" | "hh" | "hpp" | "hxx" | "h++" => Lang::Cpp,
        "csharp" | "cs" | "c#" => Lang::CSharp,
        "go" | "golang" => Lang::Go,
        "java" => Lang::Java,
        "kotlin" | "kt" | "kts" => Lang::Kotlin,
        "swift" => Lang::Swift,
        "zig" => Lang::Zig,
        "lua" => Lang::Lua,
        "php" | "phtml" => Lang::Php,
        "ruby" | "rb" | "rake" | "gemspec" => Lang::Ruby,
        "sql" => Lang::Sql,
        "elixir" | "ex" | "exs" => Lang::Elixir,
        "graphql" | "gql" => Lang::GraphQl,
        "scala" | "sc" => Lang::Scala,
        "haskell" | "hs" | "lhs" => Lang::Haskell,
        "hcl" | "terraform" | "tf" | "tfvars" => Lang::Hcl,
        "make" | "makefile" | "mk" => Lang::Make,
        "cmake" => Lang::Cmake,
        "dockerfile" | "docker" | "containerfile" => Lang::Dockerfile,
        "wgsl" | "glsl" | "hlsl" | "shader" | "vert" | "frag" => Lang::Wgsl,
        "ini" | "cfg" | "conf" | "dotenv" | "env" | "properties" => Lang::Ini,
        _ => Lang::Plain,
    }
}

/// Tokenizes one line of source code into syntax-highlighted GPUI [`TextRun`]s.
pub fn highlight_code_line(language: &str, line: &str, font: Font, dark: bool) -> Vec<TextRun> {
    let lang = normalize_language(language);
    let mut runs = Vec::new();
    let mut index = 0usize;
    let bytes = line.as_bytes();
    let trimmed_start = line.len() - line.trim_start().len();

    // TOML / INI section header line: `[section]`
    if matches!(lang, Lang::Toml | Lang::Ini)
        && line.trim_start().starts_with('[')
        && let Some(close) = line.find(']')
    {
        push_run(&mut runs, trimmed_start, TokenKind::Plain, &font, dark);
        push_run(&mut runs, close + 1 - trimmed_start, TokenKind::Tag, &font, dark);
        index = close + 1;
    }

    // C/C++ preprocessor directive line: `#include <...>`
    if matches!(lang, Lang::C | Lang::Cpp) && line.trim_start().starts_with('#') {
        push_run(&mut runs, trimmed_start, TokenKind::Plain, &font, dark);
        let rest = &line[trimmed_start..];
        let dir_end = rest
            .find(|c: char| c.is_whitespace() || c == '<' || c == '"')
            .unwrap_or(rest.len());
        push_run(&mut runs, dir_end, TokenKind::Tag, &font, dark);
        index = trimmed_start + dir_end;
    }

    // Rust attribute line: `#[derive(...)]` or `#![allow(...)]`
    if lang == Lang::Rust && (line.trim_start().starts_with("#[") || line.trim_start().starts_with("#![")) {
        push_run(&mut runs, trimmed_start, TokenKind::Plain, &font, dark);
        let rest = &line[trimmed_start..];
        if let Some(close) = rest.find(']') {
            push_run(&mut runs, close + 1, TokenKind::Tag, &font, dark);
            index = trimmed_start + close + 1;
        }
    }

    while index < bytes.len() {
        let rest = &line[index..];

        // Single-line comments (line-end comments)
        if starts_line_comment(lang, rest) {
            push_run(&mut runs, rest.len(), TokenKind::Comment, &font, dark);
            break;
        }

        // Inline HTML/XML comment: `<!-- ... -->`
        if matches!(lang, Lang::Html | Lang::Xml) && rest.starts_with("<!--") {
            let len = rest.find("-->").map(|p| p + 3).unwrap_or(rest.len());
            push_run(&mut runs, len, TokenKind::Comment, &font, dark);
            index += len;
            continue;
        }

        // Inline block comment: `/* ... */`
        if supports_block_comment(lang) && rest.starts_with("/*") {
            let len = rest.find("*/").map(|p| p + 2).unwrap_or(rest.len());
            push_run(&mut runs, len, TokenKind::Comment, &font, dark);
            index += len;
            continue;
        }

        // HTML / XML tag names: `<tag`, `</tag`, `/>`, `>`
        if matches!(lang, Lang::Html | Lang::Xml)
            && let Some(len) = scan_markup_tag_start(rest)
        {
            push_run(&mut runs, len, TokenKind::Tag, &font, dark);
            index += len;
            continue;
        }

        // Make / CMake / Bash / PowerShell variable expansion `$(VAR)` or `${VAR}`
        if matches!(lang, Lang::Make | Lang::Cmake | Lang::Bash | Lang::Dockerfile)
            && (rest.starts_with("$(") || rest.starts_with("${"))
        {
            let closer = if rest.starts_with("$(") { ')' } else { '}' };
            if let Some(end) = rest.find(closer) {
                push_run(&mut runs, end + 1, TokenKind::Type, &font, dark);
                index += end + 1;
                continue;
            }
        }

        // Decorators / CSS at-rules: `@decorator`, `@media`
        if supports_at_tag(lang) && rest.starts_with('@') {
            let after = &rest[1..];
            if after.chars().next().is_some_and(is_ident_start) {
                let len = 1 + scan_ident(after);
                push_run(&mut runs, len, TokenKind::Tag, &font, dark);
                index += len;
                continue;
            }
        }

        // Strings
        if let Some((len, kind)) = scan_string(lang, rest) {
            push_run(&mut runs, len, kind, &font, dark);
            index += len;
            continue;
        }

        let ch = rest.chars().next().unwrap_or_default();
        if ch.is_ascii_digit() {
            let len = scan_number(rest);
            push_run(&mut runs, len, TokenKind::Number, &font, dark);
            index += len;
            continue;
        }

        if is_ident_start(ch) || (lang == Lang::PowerShell && ch == '$') {
            let len = if ch == '$' {
                1 + scan_ident(&rest[1..])
            } else {
                scan_ident(rest)
            };
            let word = &rest[..len];
            let kind = if lang == Lang::PowerShell && ch == '$' && len > 1 {
                TokenKind::Type
            } else if is_keyword(lang, word) {
                TokenKind::Keyword
            } else if is_type_name(lang, word) {
                TokenKind::Type
            } else {
                TokenKind::Plain
            };
            push_run(&mut runs, len, kind, &font, dark);
            index += len;
            continue;
        }

        let len = ch.len_utf8();
        let kind = if is_punctuation(ch) {
            TokenKind::Punctuation
        } else {
            TokenKind::Plain
        };
        push_run(&mut runs, len, kind, &font, dark);
        index += len;
    }

    if runs.is_empty() {
        runs.push(TextRun {
            len: 0,
            font,
            color: to_hsla(color_for(TokenKind::Plain, dark)),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }

    runs
}

fn push_run(runs: &mut Vec<TextRun>, len: usize, kind: TokenKind, font: &Font, dark: bool) {
    if len == 0 {
        return;
    }
    let color = to_hsla(color_for(kind, dark));
    if let Some(last) = runs.last_mut()
        && last.color == color
        && last.font == *font
    {
        last.len += len;
        return;
    }
    runs.push(TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    });
}

fn starts_line_comment(lang: Lang, text: &str) -> bool {
    match lang {
        Lang::Python
        | Lang::Toml
        | Lang::Yaml
        | Lang::Bash
        | Lang::PowerShell
        | Lang::Ruby
        | Lang::Elixir
        | Lang::GraphQl
        | Lang::Make
        | Lang::Cmake
        | Lang::Dockerfile => text.starts_with('#'),
        Lang::Hcl | Lang::Php => text.starts_with('#') || text.starts_with("//"),
        Lang::Sql | Lang::Lua | Lang::Haskell => text.starts_with("--"),
        Lang::Ini => text.starts_with(';') || text.starts_with('#'),
        Lang::Rust
        | Lang::JavaScript
        | Lang::TypeScript
        | Lang::Json
        | Lang::C
        | Lang::Cpp
        | Lang::CSharp
        | Lang::Go
        | Lang::Java
        | Lang::Kotlin
        | Lang::Swift
        | Lang::Zig
        | Lang::Scala
        | Lang::Wgsl => text.starts_with("//"),
        Lang::Html | Lang::Xml | Lang::Css | Lang::Plain => false,
    }
}

fn supports_block_comment(lang: Lang) -> bool {
    matches!(
        lang,
        Lang::Rust
            | Lang::JavaScript
            | Lang::TypeScript
            | Lang::Json
            | Lang::Css
            | Lang::C
            | Lang::Cpp
            | Lang::CSharp
            | Lang::Go
            | Lang::Java
            | Lang::Kotlin
            | Lang::Swift
            | Lang::Php
            | Lang::Scala
            | Lang::Hcl
            | Lang::Wgsl
    )
}

fn supports_at_tag(lang: Lang) -> bool {
    matches!(
        lang,
        Lang::Python | Lang::Java | Lang::Kotlin | Lang::Scala | Lang::Css | Lang::TypeScript | Lang::JavaScript | Lang::Wgsl
    )
}

fn scan_markup_tag_start(rest: &str) -> Option<usize> {
    let (prefix, after) = if let Some(stripped) = rest.strip_prefix("</") {
        (2, stripped)
    } else if let Some(stripped) = rest.strip_prefix('<') {
        (1, stripped)
    } else {
        return None;
    };
    let mut len = 0usize;
    for ch in after.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.') {
            len += ch.len_utf8();
        } else {
            break;
        }
    }
    if len == 0 {
        return None;
    }
    Some(prefix + len)
}

fn scan_string(lang: Lang, text: &str) -> Option<(usize, TokenKind)> {
    let quote = text.chars().next()?;
    let is_string = match lang {
        Lang::Python | Lang::Ruby | Lang::Bash | Lang::PowerShell | Lang::Php | Lang::Sql | Lang::Lua => {
            quote == '"' || quote == '\''
        }
        Lang::Rust
        | Lang::JavaScript
        | Lang::TypeScript
        | Lang::Json
        | Lang::Go
        | Lang::C
        | Lang::Cpp
        | Lang::CSharp
        | Lang::Java
        | Lang::Kotlin
        | Lang::Swift
        | Lang::Zig
        | Lang::Scala
        | Lang::Haskell
        | Lang::Elixir
        | Lang::Hcl
        | Lang::GraphQl => quote == '"' || quote == '\'' || quote == '`',
        Lang::Toml | Lang::Yaml | Lang::Html | Lang::Css | Lang::Xml | Lang::Ini | Lang::Make | Lang::Cmake | Lang::Dockerfile | Lang::Wgsl | Lang::Plain => {
            quote == '"' || quote == '\''
        }
    };
    if !is_string {
        return None;
    }
    let mut escaped = false;
    for (offset, ch) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return Some((offset + ch.len_utf8(), TokenKind::String));
        }
    }
    Some((text.len(), TokenKind::String))
}

fn scan_number(text: &str) -> usize {
    let mut len = 0;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | 'x' | 'X') {
            len += ch.len_utf8();
        } else {
            break;
        }
    }
    len
}

fn scan_ident(text: &str) -> usize {
    let mut len = 0;
    for ch in text.chars() {
        if ch == '_' || ch.is_ascii_alphanumeric() {
            len += ch.len_utf8();
        } else {
            break;
        }
    }
    len
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

fn is_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '{' | '}'
            | '['
            | ']'
            | '('
            | ')'
            | ';'
            | ':'
            | ','
            | '.'
            | '<'
            | '>'
            | '='
            | '+'
            | '-'
            | '*'
            | '/'
            | '%'
            | '!'
            | '&'
            | '|'
            | '?'
            | '@'
    )
}

fn is_keyword(lang: Lang, word: &str) -> bool {
    match lang {
        Lang::Rust => matches!(
            word,
            "as" | "async" | "await" | "break" | "const" | "continue" | "crate" | "else"
                | "enum" | "extern" | "false" | "fn" | "for" | "if" | "impl" | "in" | "let"
                | "loop" | "match" | "mod" | "move" | "mut" | "pub" | "ref" | "return" | "self"
                | "Self" | "static" | "struct" | "super" | "trait" | "true" | "type" | "unsafe"
                | "use" | "where" | "while" | "dyn"
        ),
        Lang::JavaScript | Lang::TypeScript => matches!(
            word,
            "as" | "async" | "await" | "break" | "case" | "catch" | "class" | "const"
                | "continue" | "default" | "delete" | "do" | "else" | "enum" | "export"
                | "extends" | "false" | "finally" | "for" | "from" | "function" | "if"
                | "implements" | "import" | "in" | "interface" | "let" | "new" | "null"
                | "of" | "private" | "public" | "readonly" | "return" | "static" | "switch"
                | "this" | "throw" | "true" | "try" | "type" | "typeof" | "undefined" | "var"
                | "while" | "yield"
        ),
        Lang::Python => matches!(
            word,
            "and" | "as" | "assert" | "async" | "await" | "break" | "class" | "continue"
                | "def" | "del" | "elif" | "else" | "except" | "False" | "finally" | "for"
                | "from" | "global" | "if" | "import" | "in" | "is" | "lambda" | "None"
                | "nonlocal" | "not" | "or" | "pass" | "raise" | "return" | "True" | "try"
                | "while" | "with" | "yield"
        ),
        Lang::Json | Lang::Toml | Lang::Yaml | Lang::Ini => {
            matches!(word, "true" | "false" | "null" | "yes" | "no" | "TRUE" | "FALSE" | "NULL")
        }
        Lang::C | Lang::Cpp => matches!(
            word,
            "auto" | "break" | "case" | "class" | "const" | "constexpr" | "continue" | "default"
                | "delete" | "do" | "else" | "enum" | "extern" | "false" | "for" | "goto" | "if"
                | "inline" | "namespace" | "new" | "noexcept" | "nullptr" | "override" | "private"
                | "protected" | "public" | "return" | "sizeof" | "static" | "struct" | "switch"
                | "template" | "this" | "throw" | "true" | "try" | "typedef" | "typename" | "union"
                | "using" | "virtual" | "volatile" | "while"
        ),
        Lang::CSharp => matches!(
            word,
            "abstract" | "as" | "async" | "await" | "base" | "break" | "case" | "catch" | "class"
                | "const" | "continue" | "default" | "else" | "enum" | "false" | "finally" | "for"
                | "foreach" | "if" | "in" | "interface" | "internal" | "is" | "namespace" | "new"
                | "null" | "override" | "private" | "protected" | "public" | "readonly" | "record"
                | "return" | "sealed" | "static" | "struct" | "switch" | "this" | "throw" | "true"
                | "try" | "typeof" | "using" | "var" | "virtual" | "while"
        ),
        Lang::Go => matches!(
            word,
            "break" | "case" | "chan" | "const" | "continue" | "default" | "defer" | "else"
                | "fallthrough" | "false" | "for" | "func" | "go" | "goto" | "if" | "import"
                | "interface" | "map" | "nil" | "package" | "range" | "return" | "select"
                | "struct" | "switch" | "true" | "type" | "var"
        ),
        Lang::Java | Lang::Kotlin | Lang::Scala => matches!(
            word,
            "abstract" | "break" | "case" | "catch" | "class" | "companion" | "const" | "continue"
                | "data" | "def" | "default" | "do" | "else" | "enum" | "extends" | "false"
                | "final" | "finally" | "for" | "fun" | "if" | "implements" | "import" | "in"
                | "interface" | "is" | "lazy" | "match" | "new" | "null" | "object" | "override"
                | "package" | "private" | "protected" | "public" | "return" | "sealed" | "static"
                | "super" | "switch" | "this" | "throw" | "trait" | "true" | "try" | "val" | "var"
                | "when" | "while"
        ),
        Lang::Swift => matches!(
            word,
            "as" | "async" | "await" | "break" | "case" | "catch" | "class" | "continue" | "default"
                | "defer" | "do" | "else" | "enum" | "extension" | "false" | "for" | "func" | "guard"
                | "if" | "import" | "in" | "init" | "is" | "let" | "nil" | "override" | "private"
                | "protocol" | "public" | "return" | "self" | "static" | "struct" | "switch"
                | "throw" | "throws" | "true" | "try" | "typealias" | "var" | "where" | "while"
        ),
        Lang::Zig => matches!(
            word,
            "align" | "and" | "async" | "await" | "break" | "catch" | "comptime" | "const"
                | "continue" | "defer" | "else" | "enum" | "errdefer" | "error" | "extern"
                | "false" | "fn" | "for" | "if" | "inline" | "null" | "or" | "orelse" | "packed"
                | "pub" | "return" | "struct" | "switch" | "test" | "true" | "try" | "undefined"
                | "union" | "var" | "while"
        ),
        Lang::Lua => matches!(
            word,
            "and" | "break" | "do" | "else" | "elseif" | "end" | "false" | "for" | "function"
                | "if" | "in" | "local" | "nil" | "not" | "or" | "repeat" | "return" | "then"
                | "true" | "until" | "while"
        ),
        Lang::Php => matches!(
            word,
            "abstract" | "and" | "as" | "break" | "case" | "catch" | "class" | "const" | "continue"
                | "default" | "echo" | "else" | "elseif" | "extends" | "false" | "finally" | "fn"
                | "for" | "foreach" | "function" | "if" | "implements" | "interface" | "match"
                | "namespace" | "new" | "null" | "or" | "private" | "protected" | "public"
                | "return" | "static" | "switch" | "throw" | "true" | "try" | "use" | "while"
        ),
        Lang::Ruby => matches!(
            word,
            "and" | "begin" | "break" | "case" | "class" | "def" | "do" | "else" | "elsif" | "end"
                | "ensure" | "false" | "for" | "if" | "in" | "module" | "next" | "nil" | "not"
                | "or" | "require" | "rescue" | "return" | "self" | "then" | "true" | "unless"
                | "until" | "when" | "while" | "yield"
        ),
        Lang::Elixir => matches!(
            word,
            "after" | "alias" | "and" | "case" | "cond" | "def" | "defmodule" | "defp" | "do"
                | "else" | "end" | "false" | "fn" | "for" | "if" | "import" | "in" | "nil" | "not"
                | "or" | "raise" | "receive" | "require" | "rescue" | "true" | "try" | "unless"
                | "use" | "when" | "with"
        ),
        Lang::Haskell => matches!(
            word,
            "case" | "class" | "data" | "deriving" | "do" | "else" | "forall" | "if" | "import"
                | "in" | "infix" | "infixl" | "infixr" | "instance" | "let" | "module" | "newtype"
                | "of" | "qualified" | "then" | "type" | "where"
        ),
        Lang::GraphQl => matches!(
            word,
            "directive" | "enum" | "extend" | "false" | "fragment" | "implements" | "input"
                | "interface" | "mutation" | "null" | "on" | "query" | "scalar" | "schema"
                | "subscription" | "true" | "type" | "union"
        ),
        Lang::Hcl => matches!(
            word,
            "data" | "false" | "for" | "in" | "locals" | "module" | "null" | "output" | "provider"
                | "resource" | "terraform" | "true" | "variable"
        ),
        Lang::Bash => matches!(
            word,
            "case" | "do" | "done" | "elif" | "else" | "esac" | "export" | "fi" | "for"
                | "function" | "if" | "in" | "local" | "return" | "select" | "then" | "unset"
                | "until" | "while"
        ),
        Lang::Make => matches!(
            word,
            "define" | "else" | "endef" | "endif" | "export" | "ifdef" | "ifeq" | "ifndef"
                | "ifneq" | "include" | "override" | "unexport"
        ),
        Lang::Wgsl => matches!(
            word,
            "alias" | "break" | "case" | "const" | "continue" | "default" | "discard" | "else"
                | "enable" | "false" | "fn" | "for" | "if" | "let" | "loop" | "override" | "return"
                | "struct" | "switch" | "true" | "var" | "while" | "uniform" | "in" | "out"
        ),
        Lang::Sql => {
            let upper = word.to_ascii_uppercase();
            matches!(
                upper.as_str(),
                "SELECT" | "FROM" | "WHERE" | "INSERT" | "INTO" | "VALUES" | "UPDATE" | "SET"
                    | "DELETE" | "CREATE" | "TABLE" | "DROP" | "ALTER" | "JOIN" | "LEFT" | "RIGHT"
                    | "INNER" | "OUTER" | "ON" | "AS" | "AND" | "OR" | "NOT" | "NULL" | "IS" | "IN"
                    | "ORDER" | "BY" | "GROUP" | "HAVING" | "LIMIT" | "OFFSET" | "DISTINCT" | "UNION"
                    | "PRIMARY" | "KEY" | "FOREIGN" | "REFERENCES" | "INDEX" | "TRUE" | "FALSE"
            )
        }
        Lang::Cmake => {
            let lower = word.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "cmake_minimum_required" | "project" | "add_executable" | "add_library"
                    | "target_link_libraries" | "target_include_directories" | "set" | "option"
                    | "if" | "elseif" | "else" | "endif" | "foreach" | "endforeach" | "function"
                    | "endfunction" | "macro" | "endmacro" | "find_package" | "install" | "include"
            )
        }
        Lang::Dockerfile => {
            let upper = word.to_ascii_uppercase();
            matches!(
                upper.as_str(),
                "FROM" | "AS" | "RUN" | "CMD" | "LABEL" | "EXPOSE" | "ENV" | "ADD" | "COPY"
                    | "ENTRYPOINT" | "VOLUME" | "USER" | "WORKDIR" | "ARG" | "ONBUILD" | "STOPSIGNAL"
                    | "HEALTHCHECK" | "SHELL"
            )
        }
        Lang::PowerShell => {
            let lower = word.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "function" | "param" | "if" | "elseif" | "else" | "foreach" | "for" | "while"
                    | "switch" | "return" | "try" | "catch" | "finally" | "throw" | "begin"
                    | "process" | "end" | "class" | "enum" | "using" | "true" | "false" | "null"
            )
        }
        Lang::Css => matches!(
            word,
            "important" | "inherit" | "initial" | "unset" | "none" | "auto" | "solid" | "flex"
                | "grid" | "block" | "inline" | "relative" | "absolute" | "fixed" | "sticky"
        ),
        Lang::Html | Lang::Xml | Lang::Plain => false,
    }
}

fn is_type_name(lang: Lang, word: &str) -> bool {
    match lang {
        Lang::Rust => matches!(
            word,
            "bool" | "char" | "str" | "String" | "Vec" | "Option" | "Result" | "Box" | "Arc" | "Rc"
                | "i8" | "i16" | "i32" | "i64" | "i128" | "isize"
                | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "f32" | "f64"
        ),
        Lang::Go => matches!(
            word,
            "bool" | "byte" | "error" | "float32" | "float64" | "int" | "int8" | "int16" | "int32"
                | "int64" | "rune" | "string" | "uint" | "uint8" | "uint16" | "uint32" | "uint64"
        ),
        Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Zig => {
            matches!(
                word,
                "void" | "bool" | "boolean" | "char" | "short" | "int" | "long" | "float" | "double"
                    | "size_t" | "int8_t" | "int16_t" | "int32_t" | "int64_t"
                    | "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t"
                    | "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64" | "f32" | "f64"
                    | "String" | "Int" | "Bool" | "Double" | "Float" | "Unit" | "Any"
            )
        }
        Lang::TypeScript => matches!(
            word,
            "string" | "number" | "boolean" | "unknown" | "never" | "void" | "any" | "object"
                | "Promise" | "Array" | "Record" | "Partial" | "Readonly"
        ),
        Lang::Wgsl => matches!(
            word,
            "f32" | "f16" | "i32" | "u32" | "bool" | "vec2" | "vec3" | "vec4" | "mat2x2" | "mat3x3"
                | "mat4x4" | "array" | "texture_2d" | "sampler"
        ),
        _ => false,
    }
}

fn color_for(kind: TokenKind, dark: bool) -> Color {
    if dark {
        match kind {
            TokenKind::Plain => Color::hex(0xd6deeb),
            TokenKind::Keyword => Color::hex(0xff7ab2),
            TokenKind::Type => Color::hex(0x82aaff),
            TokenKind::String => Color::hex(0xe6db74),
            TokenKind::Comment => Color::hex(0x7f8c8d),
            TokenKind::Number => Color::hex(0xf78c6c),
            TokenKind::Punctuation => Color::hex(0x89ddff),
            TokenKind::Tag => Color::hex(0xc792ea),
        }
    } else {
        match kind {
            TokenKind::Plain => Color::hex(0x1f2937),
            TokenKind::Keyword => Color::hex(0xbe185d),
            TokenKind::Type => Color::hex(0x1d4ed8),
            TokenKind::String => Color::hex(0x047857),
            TokenKind::Comment => Color::hex(0x64748b),
            TokenKind::Number => Color::hex(0xc2410c),
            TokenKind::Punctuation => Color::hex(0x2563eb),
            TokenKind::Tag => Color::hex(0x7e22ce),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontFeatures, FontStyle, FontWeight};
    use gpui_duckx_theme::MONO_FONT_FAMILY;

    fn test_font() -> Font {
        Font {
            family: MONO_FONT_FAMILY.into(),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        }
    }

    #[test]
    fn preserves_byte_lengths_across_expanded_languages() {
        let samples = [
            ("rust", "pub fn main() { let x: i32 = 42; } // สวัสดี"),
            ("python", "@decorator\ndef f(x): return 'ok' # note"),
            ("sql", "SELECT id, name FROM users WHERE active = TRUE; -- filter"),
            ("bash", "export PATH=\"$HOME/bin:${PATH}\" # shell"),
            ("html", "<div class=\"card\"><!-- comment --></div>"),
            ("css", "@media (min-width: 600px) { /* responsive */ }"),
            ("yaml", "enabled: true # flag"),
            ("toml", "[dependencies]\nserde = \"1.0\""),
            ("cpp", "#include <vector> // header"),
            ("go", "func main() { var s string = \"hi\" }"),
            ("zig", "pub fn add(a: i32, b: i32) i32 { return a + b; }"),
            ("dockerfile", "FROM rust:1.88 AS builder"),
            ("make", "all: $(TARGET) # build"),
            ("powershell", "function Get-Item { param($Name) return $true }"),
            ("wgsl", "fn fs_main() -> vec4<f32> { return vec4(1.0); }"),
            ("ini", "[section]\nkey = value ; comment"),
        ];
        let font = test_font();
        for (lang, line) in samples {
            let runs = highlight_code_line(lang, line, font.clone(), true);
            let total: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(total, line.len(), "byte length mismatch for {lang}: {line}");
        }
    }

    #[test]
    fn highlights_keywords_comments_and_tags_accurately() {
        let font = test_font();
        let kw = to_hsla(Color::hex(0xff7ab2));
        let cm = to_hsla(Color::hex(0x7f8c8d));
        let tag = to_hsla(Color::hex(0xc792ea));

        let sql = highlight_code_line("sql", "select * from t -- end", font.clone(), true);
        assert_eq!(sql[0].color, kw);
        assert_eq!(sql.last().unwrap().color, cm);

        let html = highlight_code_line("html", "<div>", font.clone(), true);
        assert_eq!(html[0].color, tag);

        let df = highlight_code_line("dockerfile", "FROM alpine", font.clone(), true);
        assert_eq!(df[0].color, kw);

        let toml = highlight_code_line("toml", "[package]", font.clone(), true);
        assert_eq!(toml[0].color, tag);
    }
}
