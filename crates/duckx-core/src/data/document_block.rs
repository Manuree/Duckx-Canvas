//! Code block and Markdown document payloads, theming, filename sanitization, and formatting.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::data::payload::{
    MAX_CORNER_RADIUS, MAX_FONT_SIZE, MAX_LINE_HEIGHT, MAX_TEXT_PADDING, MIN_FONT_SIZE,
    MIN_LINE_HEIGHT, Rgba,
};

const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a as f32 / 255.0,
    }
}

/// Visual theme for [`CodeBlock`] and [`Markdown`] canvas documents.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum DocumentTheme {
    #[default]
    Dark,
    Light,
}

impl DocumentTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("light") {
            Self::Light
        } else {
            Self::Dark
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn toggle_icon(self) -> &'static str {
        match self {
            Self::Dark => "sun",
            Self::Light => "moon",
        }
    }

    pub fn fill(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0x11, 0x18, 0x27, 0xff),
            Self::Light => rgba8(0xf8, 0xfa, 0xfc, 0xff),
        }
    }

    pub fn stroke(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0x6b, 0x72, 0x80, 0x80),
            Self::Light => rgba8(0x94, 0xa3, 0xb8, 0x80),
        }
    }

    pub fn header_bg(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0xff, 0xff, 0xff, 0x10),
            Self::Light => rgba8(0x0f, 0x17, 0x2a, 0x08),
        }
    }

    pub fn header_border(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0xff, 0xff, 0xff, 0x14),
            Self::Light => rgba8(0x0f, 0x17, 0x2a, 0x14),
        }
    }

    pub fn text_color(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0xd6, 0xde, 0xeb, 0xff),
            Self::Light => rgba8(0x1f, 0x29, 0x37, 0xff),
        }
    }

    pub fn muted_color(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0x9c, 0xa3, 0xaf, 0xff),
            Self::Light => rgba8(0x47, 0x55, 0x69, 0xff),
        }
    }

    pub fn accent_color(self) -> Rgba {
        self.muted_color()
    }

    pub fn hover_bg(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0xff, 0xff, 0xff, 0x12),
            Self::Light => rgba8(0x0f, 0x17, 0x2a, 0x0d),
        }
    }

    pub fn code_block_bg(self) -> Rgba {
        match self {
            Self::Dark => rgba8(0xff, 0xff, 0xff, 0x10),
            Self::Light => rgba8(0x00, 0x00, 0x00, 0x0d),
        }
    }
}

/// Metadata for a supported code block language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeLanguageInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub default_ext: &'static str,
}

/// Ordered catalog of supported syntax-highlighting languages (modeled on `duckx-code`).
pub const CODE_LANGUAGES: &[CodeLanguageInfo] = &[
    CodeLanguageInfo { id: "rust", label: "Rust", default_ext: "rs" },
    CodeLanguageInfo { id: "python", label: "Python", default_ext: "py" },
    CodeLanguageInfo { id: "js", label: "JavaScript", default_ext: "js" },
    CodeLanguageInfo { id: "ts", label: "TypeScript", default_ext: "ts" },
    CodeLanguageInfo { id: "json", label: "JSON", default_ext: "json" },
    CodeLanguageInfo { id: "toml", label: "TOML", default_ext: "toml" },
    CodeLanguageInfo { id: "yaml", label: "YAML", default_ext: "yaml" },
    CodeLanguageInfo { id: "html", label: "HTML", default_ext: "html" },
    CodeLanguageInfo { id: "css", label: "CSS", default_ext: "css" },
    CodeLanguageInfo { id: "xml", label: "XML", default_ext: "xml" },
    CodeLanguageInfo { id: "bash", label: "Bash / Shell", default_ext: "sh" },
    CodeLanguageInfo { id: "powershell", label: "PowerShell", default_ext: "ps1" },
    CodeLanguageInfo { id: "c", label: "C", default_ext: "c" },
    CodeLanguageInfo { id: "cpp", label: "C++", default_ext: "cpp" },
    CodeLanguageInfo { id: "csharp", label: "C#", default_ext: "cs" },
    CodeLanguageInfo { id: "go", label: "Go", default_ext: "go" },
    CodeLanguageInfo { id: "java", label: "Java", default_ext: "java" },
    CodeLanguageInfo { id: "kotlin", label: "Kotlin", default_ext: "kt" },
    CodeLanguageInfo { id: "swift", label: "Swift", default_ext: "swift" },
    CodeLanguageInfo { id: "zig", label: "Zig", default_ext: "zig" },
    CodeLanguageInfo { id: "lua", label: "Lua", default_ext: "lua" },
    CodeLanguageInfo { id: "php", label: "PHP", default_ext: "php" },
    CodeLanguageInfo { id: "ruby", label: "Ruby", default_ext: "rb" },
    CodeLanguageInfo { id: "sql", label: "SQL", default_ext: "sql" },
    CodeLanguageInfo { id: "elixir", label: "Elixir", default_ext: "ex" },
    CodeLanguageInfo { id: "graphql", label: "GraphQL", default_ext: "graphql" },
    CodeLanguageInfo { id: "scala", label: "Scala", default_ext: "scala" },
    CodeLanguageInfo { id: "haskell", label: "Haskell", default_ext: "hs" },
    CodeLanguageInfo { id: "hcl", label: "HCL / Terraform", default_ext: "tf" },
    CodeLanguageInfo { id: "make", label: "Makefile", default_ext: "mk" },
    CodeLanguageInfo { id: "cmake", label: "CMake", default_ext: "cmake" },
    CodeLanguageInfo { id: "dockerfile", label: "Dockerfile", default_ext: "dockerfile" },
    CodeLanguageInfo { id: "wgsl", label: "WGSL / Shader", default_ext: "wgsl" },
    CodeLanguageInfo { id: "ini", label: "INI / Config", default_ext: "ini" },
    CodeLanguageInfo { id: "plain", label: "Plain Text", default_ext: "txt" },
];

/// Normalizes a language identifier or alias to its canonical [`CODE_LANGUAGES`] id.
pub fn normalize_code_language(language: &str) -> &'static str {
    match language.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => "rust",
        "python" | "py" | "pyi" => "python",
        "javascript" | "js" | "jsx" | "mjs" | "cjs" => "js",
        "typescript" | "ts" | "tsx" | "mts" | "cts" => "ts",
        "json" | "jsonc" | "json5" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "html" | "htm" => "html",
        "css" | "scss" | "sass" | "less" => "css",
        "xml" | "xsd" | "plist" | "xsl" => "xml",
        "bash" | "sh" | "shell" | "zsh" | "fish" => "bash",
        "powershell" | "ps1" | "psm1" | "psd1" | "pwsh" => "powershell",
        "c" | "h" => "c",
        "cpp" | "c++" | "cxx" | "cc" | "hh" | "hpp" | "hxx" | "h++" => "cpp",
        "csharp" | "cs" | "c#" => "csharp",
        "go" | "golang" => "go",
        "java" => "java",
        "kotlin" | "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "zig" => "zig",
        "lua" => "lua",
        "php" | "phtml" => "php",
        "ruby" | "rb" | "rake" | "gemspec" => "ruby",
        "sql" => "sql",
        "elixir" | "ex" | "exs" => "elixir",
        "graphql" | "gql" => "graphql",
        "scala" | "sc" => "scala",
        "haskell" | "hs" | "lhs" => "haskell",
        "hcl" | "terraform" | "tf" | "tfvars" => "hcl",
        "make" | "makefile" | "mk" => "make",
        "cmake" => "cmake",
        "dockerfile" | "docker" | "containerfile" => "dockerfile",
        "wgsl" | "glsl" | "hlsl" | "shader" | "vert" | "frag" => "wgsl",
        "ini" | "cfg" | "conf" | "dotenv" | "env" | "properties" => "ini",
        _ => "plain",
    }
}

/// Canonical file extension for a code language name.
pub fn code_extension_for_language(language: &str) -> &'static str {
    let id = normalize_code_language(language);
    CODE_LANGUAGES
        .iter()
        .find(|info| info.id == id)
        .map(|info| info.default_ext)
        .unwrap_or("txt")
}

/// Infers a syntax-highlighting language from a filename (special basenames + extensions).
pub fn code_language_from_filename(filename: &str) -> Option<&'static str> {
    let basename = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim()
        .to_ascii_lowercase();
    match basename.as_str() {
        "makefile" | "gnumakefile" => return Some("make"),
        "cmakelists.txt" => return Some("cmake"),
        "rakefile" | "gemfile" => return Some("ruby"),
        "dockerfile" | "containerfile" => return Some("dockerfile"),
        ".bashrc" | ".zshrc" | ".bash_profile" | ".profile" => return Some("bash"),
        ".gitignore" | ".gitattributes" | ".editorconfig" | ".env" => return Some("ini"),
        _ => {}
    }
    let ext = Path::new(&basename)
        .extension()
        .and_then(|ext| ext.to_str())?
        .to_ascii_lowercase();
    let lang = code_language_from_extension(&ext);
    (lang != "plain").then_some(lang)
}

/// Maps a dropped file extension to a code block language label.
pub fn code_language_from_extension(ext: &str) -> &'static str {
    match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "py" | "pyi" => "python",
        "js" | "jsx" | "mjs" | "cjs" => "js",
        "ts" | "tsx" | "mts" | "cts" => "ts",
        "json" | "jsonc" | "json5" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "html" | "htm" => "html",
        "css" | "scss" | "sass" | "less" => "css",
        "xml" | "xsd" | "plist" | "xsl" => "xml",
        "sh" | "bash" | "zsh" | "fish" => "bash",
        "ps1" | "psm1" | "psd1" => "powershell",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "c++" | "hh" | "hpp" | "hxx" | "h++" => "cpp",
        "cs" => "csharp",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "zig" => "zig",
        "lua" => "lua",
        "php" | "phtml" => "php",
        "rb" | "rake" | "gemspec" => "ruby",
        "sql" => "sql",
        "ex" | "exs" => "elixir",
        "graphql" | "gql" => "graphql",
        "scala" | "sc" => "scala",
        "hs" | "lhs" => "haskell",
        "hcl" | "tf" | "tfvars" => "hcl",
        "mk" => "make",
        "cmake" => "cmake",
        "dockerfile" => "dockerfile",
        "wgsl" | "glsl" | "hlsl" | "vert" | "frag" => "wgsl",
        "ini" | "cfg" | "conf" | "env" | "properties" => "ini",
        _ => "plain",
    }
}

/// Returns `true` if `filename` is recognized as a supported code or plain-text file.
pub fn is_supported_code_filename(filename: &str) -> bool {
    if code_language_from_filename(filename).is_some() {
        return true;
    }
    Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "txt"
                    | "log"
                    | "csv"
                    | "tsv"
                    | "env"
                    | "conf"
                    | "cfg"
                    | "ini"
                    | "properties"
                    | "lock"
                    | "diff"
                    | "patch"
                    | "gitignore"
                    | "editorconfig"
            )
        })
}

/// Returns `true` if `path` is recognized as a supported code or plain-text file.
pub fn is_supported_code_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_supported_code_filename)
}

fn sanitize_basename(filename: &str) -> String {
    let basename = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    let mut out = String::with_capacity(basename.len().min(180));
    for ch in basename.chars() {
        if out.chars().count() >= 180 {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

/// Sanitizes a code block filename, falling back to `code.<ext>` when invalid.
pub fn sanitize_code_filename(filename: &str, fallback_language: &str) -> String {
    let out = sanitize_basename(filename);
    if out.is_empty() || out == "." || out == ".." {
        format!("code.{}", code_extension_for_language(fallback_language))
    } else {
        out
    }
}

/// Default filename for a newly created code block.
pub fn default_code_filename(index: usize, language: &str) -> String {
    format!("code-{index}.{}", code_extension_for_language(language))
}

/// Sanitizes a Markdown filename and guarantees a `.md` or `.markdown` extension.
pub fn sanitize_markdown_filename(filename: &str, fallback_index: usize) -> String {
    let mut out = sanitize_basename(filename);
    if out.is_empty() || out == "." || out == ".." {
        out = format!("markdown-{fallback_index}.md");
    }
    let ext_is_md = Path::new(&out)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown"));
    if !ext_is_md {
        out.push_str(".md");
    }
    out
}

/// Default filename for a newly created Markdown document.
pub fn default_markdown_filename(index: usize) -> String {
    format!("markdown-{index}.md")
}

/// Syntax-highlighted source code card on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlock {
    pub code: Arc<str>,
    pub filename: Arc<str>,
    pub language: Arc<str>,
    pub theme: DocumentTheme,
    pub font_family: Option<Arc<str>>,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub corner_radius: f32,
}

impl CodeBlock {
    pub const DEFAULT_WIDTH: f32 = 360.0;
    pub const DEFAULT_HEIGHT: f32 = 220.0;
    pub const HEADER_HEIGHT: f32 = 30.0;
    pub const DEFAULT_FONT_SIZE: f32 = 14.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 21.0;
    pub const DEFAULT_PADDING: f32 = 12.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 8.0;
    pub const MIN_WIDTH: f32 = 120.0;
    pub const MIN_HEIGHT: f32 = 64.0;
    pub const DEFAULT_CODE: &'static str = "fn main() {\n    println!(\"Hello, Duckx\");\n}";

    pub fn new(
        code: impl AsRef<str>,
        language: impl AsRef<str>,
        filename: impl AsRef<str>,
    ) -> Self {
        let theme = DocumentTheme::Dark;
        let lang = language.as_ref().trim();
        let lang = if lang.is_empty() { "plain" } else { lang };
        let sanitized_name = sanitize_code_filename(filename.as_ref(), lang);
        Self {
            code: Arc::from(code.as_ref()),
            filename: Arc::from(sanitized_name),
            language: Arc::from(lang),
            theme,
            font_family: None,
            width: Self::DEFAULT_WIDTH,
            height: Self::DEFAULT_HEIGHT,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            padding: Self::DEFAULT_PADDING,
            fill: theme.fill(),
            stroke: theme.stroke(),
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
        }
    }

    pub fn set_code(&mut self, code: impl AsRef<str>) {
        self.code = Arc::from(code.as_ref());
    }

    pub fn splice_code(&mut self, range: Range<usize>, replacement: &str) {
        self.code = Arc::from(splice_utf8(&self.code, range, replacement));
    }

    pub fn set_filename(&mut self, filename: impl AsRef<str>) {
        let sanitized = sanitize_code_filename(filename.as_ref(), &self.language);
        if let Some(inferred) = code_language_from_filename(&sanitized) {
            self.language = Arc::from(inferred);
        }
        self.filename = Arc::from(sanitized);
    }

    pub fn set_language(&mut self, language: impl AsRef<str>) {
        let lang = language.as_ref().trim();
        let lang = if lang.is_empty() { "plain" } else { lang };
        self.language = Arc::from(lang);
    }

    pub fn set_theme(&mut self, theme: DocumentTheme) {
        self.theme = theme;
        self.fill = theme.fill();
        self.stroke = theme.stroke();
    }

    pub fn toggle_theme(&mut self) {
        self.set_theme(self.theme.toggled());
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = (self.font_size * ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT);
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = (self.font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = (self.font_size * ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT);
        self.padding = (self.padding * factor).clamp(0.0, MAX_TEXT_PADDING);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS);
    }

    pub fn source_line_count(&self) -> usize {
        let source = if self.code.is_empty() {
            Self::DEFAULT_CODE
        } else {
            self.code.as_ref()
        };
        source.split('\n').count().max(1)
    }

    pub fn visible_line_capacity(&self) -> usize {
        visible_line_capacity(
            self.height,
            Self::HEADER_HEIGHT,
            self.padding,
            self.line_height,
        )
    }

    pub fn max_scroll_line(&self) -> usize {
        self.source_line_count()
            .saturating_sub(self.visible_line_capacity().max(1))
    }
}

/// Quick Markdown formatting actions exposed on the contextual toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownFormat {
    Heading,
    Bold,
    Italic,
    Strike,
    BulletList,
    NumberList,
    Quote,
    Link,
}

/// Markdown document card on the canvas with preview/source toggle and mini formatting toolbar.
#[derive(Clone, Debug, PartialEq)]
pub struct Markdown {
    pub markdown: Arc<str>,
    pub filename: Arc<str>,
    pub theme: DocumentTheme,
    pub font_family: Option<Arc<str>>,
    pub preview: bool,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub corner_radius: f32,
    pub text_color: Rgba,
    pub muted_color: Rgba,
    pub accent_color: Rgba,
}

impl Markdown {
    pub const DEFAULT_WIDTH: f32 = 360.0;
    pub const DEFAULT_HEIGHT: f32 = 240.0;
    pub const HEADER_HEIGHT: f32 = 30.0;
    pub const DEFAULT_FONT_SIZE: f32 = 14.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 21.0;
    pub const DEFAULT_PADDING: f32 = 12.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 8.0;
    pub const MIN_WIDTH: f32 = 120.0;
    pub const MIN_HEIGHT: f32 = 64.0;
    pub const DEFAULT_MARKDOWN: &'static str = "# Untitled\n\nStart writing with the mini toolbar.";

    pub fn new(markdown: impl AsRef<str>, filename: impl AsRef<str>) -> Self {
        let theme = DocumentTheme::Dark;
        let sanitized = sanitize_markdown_filename(filename.as_ref(), 1);
        Self {
            markdown: Arc::from(markdown.as_ref()),
            filename: Arc::from(sanitized),
            theme,
            font_family: None,
            preview: true,
            width: Self::DEFAULT_WIDTH,
            height: Self::DEFAULT_HEIGHT,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            padding: Self::DEFAULT_PADDING,
            fill: theme.fill(),
            stroke: theme.stroke(),
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            text_color: theme.text_color(),
            muted_color: theme.muted_color(),
            accent_color: theme.accent_color(),
        }
    }

    pub fn set_markdown(&mut self, markdown: impl AsRef<str>) {
        self.markdown = Arc::from(markdown.as_ref());
    }

    pub fn splice_markdown(&mut self, range: Range<usize>, replacement: &str) {
        self.markdown = Arc::from(splice_utf8(&self.markdown, range, replacement));
    }

    pub fn set_filename(&mut self, filename: impl AsRef<str>, fallback_index: usize) {
        let sanitized = sanitize_markdown_filename(filename.as_ref(), fallback_index);
        self.filename = Arc::from(sanitized);
    }

    pub fn set_theme(&mut self, theme: DocumentTheme) {
        self.theme = theme;
        self.fill = theme.fill();
        self.stroke = theme.stroke();
        self.text_color = theme.text_color();
        self.muted_color = theme.muted_color();
        self.accent_color = theme.accent_color();
    }

    pub fn toggle_theme(&mut self) {
        self.set_theme(self.theme.toggled());
    }

    pub fn toggle_preview(&mut self) {
        self.preview = !self.preview;
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = (self.font_size * ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT);
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = (self.font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = (self.font_size * ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT);
        self.padding = (self.padding * factor).clamp(0.0, MAX_TEXT_PADDING);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS);
    }

    /// Applies `format` to `selection` when non-empty (returning the updated range),
    /// or to the whole document when `selection` is `None` or empty.
    pub fn apply_format(
        &mut self,
        format: MarkdownFormat,
        selection: Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        let source = self.markdown.as_ref();
        if let Some(range) = selection {
            let start = floor_char_boundary(source, range.start);
            let end = ceil_char_boundary(source, range.end).max(start);
            if start < end {
                let (next, updated_range) = apply_format_to_range(source, start..end, format);
                self.markdown = Arc::from(next);
                return Some(updated_range);
            }
        }
        let next = match format {
            MarkdownFormat::Heading => markdown_set_heading(source, 2),
            MarkdownFormat::Bold => markdown_wrap_document(source, "**", "**"),
            MarkdownFormat::Italic => markdown_wrap_document(source, "*", "*"),
            MarkdownFormat::Strike => markdown_wrap_document(source, "~~", "~~"),
            MarkdownFormat::BulletList => markdown_prefix_lines(source, "- "),
            MarkdownFormat::NumberList => markdown_number_lines(source),
            MarkdownFormat::Quote => markdown_prefix_lines(source, "> "),
            MarkdownFormat::Link => markdown_wrap_document(source, "[", "](https://example.com)"),
        };
        self.markdown = Arc::from(next);
        None
    }

    pub fn source_line_count(&self) -> usize {
        let source = if self.markdown.is_empty() {
            "# Untitled"
        } else {
            self.markdown.as_ref()
        };
        source.split('\n').count().max(1)
    }

    pub fn visible_line_capacity(&self) -> usize {
        visible_line_capacity(
            self.height,
            Self::HEADER_HEIGHT,
            self.padding,
            self.line_height,
        )
    }

    pub fn max_scroll_line(&self) -> usize {
        self.source_line_count()
            .saturating_sub(self.visible_line_capacity().max(1))
    }

    /// Estimated height of the rendered Markdown preview body in world units.
    pub fn estimate_preview_content_height(&self) -> f32 {
        let mut height = 0.0_f32;
        let mut has_block = false;
        let mut in_code = false;
        let mut code_lines: Vec<&str> = Vec::new();
        let line_h = self.line_height.max(8.0);
        let font_size = self.font_size.max(6.0);
        let content_width = (self.width - self.padding * 2.0).max(1.0);

        let push_code = |height: &mut f32, has_block: &mut bool, code_lines: &mut Vec<&str>| {
            if code_lines.is_empty() {
                return;
            }
            let code_font = (font_size * 0.88).max(6.0);
            let code_line_h = (line_h * 0.92).max(8.0);
            let code_width = (content_width - 16.0).max(1.0);
            let wrapped_lines: usize = code_lines
                .iter()
                .map(|line| estimate_wrapped_line_count(line, code_width, code_font, 0.62))
                .sum();
            *height += 16.0 + wrapped_lines.max(1) as f32 * code_line_h + 10.0;
            *has_block = true;
            code_lines.clear();
        };

        let lines: Vec<&str> = self.markdown.lines().collect();
        let mut i = 0usize;
        while i < lines.len() {
            let line = lines[i].trim_end();
            if line.trim_start().starts_with("```") {
                if in_code {
                    push_code(&mut height, &mut has_block, &mut code_lines);
                    in_code = false;
                } else {
                    in_code = true;
                }
                i += 1;
                continue;
            }
            if in_code {
                code_lines.push(line);
                i += 1;
                continue;
            }

            let trimmed = line.trim();
            if trimmed.is_empty() {
                height += 7.0;
                has_block = true;
                i += 1;
                continue;
            }

            if trimmed == "---" || trimmed == "***" || trimmed == "___" {
                height += 1.0 + 12.0;
                has_block = true;
                i += 1;
                continue;
            }

            if i + 1 < lines.len()
                && let Some(header_cells) = parse_table_row_cells(line)
                && is_table_separator_line(lines[i + 1], header_cells.len())
            {
                let col_count = header_cells.len();
                let cell_font = (font_size * 0.94).max(6.0);
                let cell_line_h = (line_h * 0.94).max(8.0);
                let col_text_width = (content_width / col_count as f32 - 16.0).max(1.0);
                let row_height = |cells: &[&str], char_factor: f32| -> f32 {
                    let max_lines = cells
                        .iter()
                        .map(|cell| {
                            let plain = strip_inline_markdown(cell);
                            estimate_wrapped_line_count(&plain, col_text_width, cell_font, char_factor)
                        })
                        .max()
                        .unwrap_or(1)
                        .max(1);
                    max_lines as f32 * cell_line_h + 8.0
                };
                height += 10.0 + row_height(&header_cells, 0.62);
                i += 2;
                while i < lines.len() {
                    let row_line = lines[i].trim_end();
                    let row_trimmed = row_line.trim();
                    if row_trimmed.is_empty()
                        || row_trimmed.starts_with("```")
                        || row_trimmed.starts_with('#')
                        || !row_trimmed.contains('|')
                    {
                        break;
                    }
                    let Some(row_cells) = parse_table_row_cells(row_line) else {
                        break;
                    };
                    height += row_height(&row_cells, 0.58);
                    i += 1;
                }
                has_block = true;
                continue;
            }

            let hashes = trimmed.chars().take_while(|ch| *ch == '#').count().min(6);
            if hashes > 0 && trimmed.chars().nth(hashes) == Some(' ') {
                let factor = match hashes {
                    1 => 1.55,
                    2 => 1.34,
                    3 => 1.18,
                    _ => 1.05,
                };
                let h_font = (font_size * factor).max(6.0);
                let h_line = (line_h * factor).max(8.0);
                let top_mt = if !has_block {
                    0.0
                } else if hashes <= 2 {
                    8.0
                } else {
                    5.0
                };
                let heading_text = strip_inline_markdown(trimmed[hashes + 1..].trim());
                let wrapped =
                    estimate_wrapped_line_count(&heading_text, content_width, h_font, 0.62);
                height += top_mt + 3.0 + wrapped as f32 * h_line;
                has_block = true;
                i += 1;
                continue;
            }

            let (prefix, body, avail_width) = if let Some(rest) = trimmed.strip_prefix("- ") {
                ("• ", rest, content_width)
            } else if let Some(rest) = trimmed.strip_prefix("* ") {
                ("• ", rest, content_width)
            } else if let Some(rest) = trimmed.strip_prefix("> ") {
                ("", rest, (content_width - 11.0).max(1.0))
            } else {
                ("", trimmed, content_width)
            };
            let plain = if prefix.is_empty() {
                strip_inline_markdown(body)
            } else {
                format!("{prefix}{}", strip_inline_markdown(body))
            };
            let wrapped = estimate_wrapped_line_count(&plain, avail_width, font_size, 0.58);
            height += 2.0 + wrapped as f32 * line_h;
            has_block = true;
            i += 1;
        }

        if in_code {
            push_code(&mut height, &mut has_block, &mut code_lines);
        }

        if height == 0.0 {
            height = line_h;
        }

        height
    }

    pub fn visible_preview_height(&self) -> f32 {
        (self.height - Self::HEADER_HEIGHT - self.padding * 2.0).max(0.0)
    }

    pub fn max_preview_scroll_offset(&self) -> f32 {
        (self.estimate_preview_content_height() - self.visible_preview_height()).max(0.0)
    }
}

fn visible_line_capacity(
    object_height: f32,
    header_height: f32,
    padding: f32,
    line_height: f32,
) -> usize {
    ((object_height - header_height - padding * 2.0) / line_height.max(1.0))
        .floor()
        .max(0.0) as usize
}

fn parse_table_row_cells(line: &str) -> Option<Vec<&str>> {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return None;
    }
    let mut cells: Vec<&str> = trimmed.split('|').collect();
    if trimmed.starts_with('|') && !cells.is_empty() {
        cells.remove(0);
    }
    if trimmed.ends_with('|') && cells.last().is_some_and(|c| c.is_empty()) {
        cells.pop();
    }
    let cells: Vec<&str> = cells.into_iter().map(str::trim).collect();
    if cells.is_empty() { None } else { Some(cells) }
}

fn is_table_separator_line(line: &str, expected_cols: usize) -> bool {
    let Some(cells) = parse_table_row_cells(line) else {
        return false;
    };
    if cells.len() != expected_cols || expected_cols == 0 {
        return false;
    }
    cells.iter().all(|cell| {
        if cell.is_empty() {
            return false;
        }
        let core = cell.strip_prefix(':').unwrap_or(cell);
        let core = core.strip_suffix(':').unwrap_or(core);
        !core.is_empty() && core.chars().all(|ch| ch == '-')
    })
}

fn strip_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(label_end_rel) = input[i + 1..].find("](")
        {
            let label_start = i + 1;
            let label_end = label_start + label_end_rel;
            let url_start = label_end + 2;
            if let Some(url_end_rel) = input[url_start..].find(')') {
                out.push_str(&input[label_start..label_end]);
                i = url_start + url_end_rel + 1;
                continue;
            }
        }
        if bytes[i] == b'`' {
            i += 1;
            continue;
        }
        if bytes[i] == b'*' || bytes[i] == b'~' {
            let marker = bytes[i];
            let mut j = i;
            while j < bytes.len() && bytes[j] == marker {
                j += 1;
            }
            if j - i <= 2 {
                i = j;
                continue;
            }
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{0E31}'
            | '\u{0E34}'..='\u{0E3A}'
            | '\u{0E47}'..='\u{0E4E}'
            | '\u{0EB1}'
            | '\u{0EB4}'..='\u{0EBC}'
            | '\u{0EC8}'..='\u{0ECD}'
    )
}

fn char_display_width_units(ch: char) -> f32 {
    if is_combining_mark(ch) {
        0.0
    } else if ch == ' ' {
        0.35
    } else if ch.is_ascii() {
        1.0
    } else if ('\u{0E00}'..='\u{0E7F}').contains(&ch) {
        // Thai base glyphs are roughly similar width to Latin glyphs.
        1.0
    } else if ('\u{2E80}'..='\u{9FFF}').contains(&ch)
        || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
        || ('\u{FF00}'..='\u{FFEF}').contains(&ch)
    {
        1.8
    } else {
        1.0
    }
}

fn estimate_wrapped_line_count(text: &str, max_width: f32, font_size: f32, char_factor: f32) -> usize {
    if max_width <= 0.0 || font_size <= 0.0 {
        return 1;
    }
    let total_width: f32 = text
        .chars()
        .map(|ch| char_display_width_units(ch) * font_size * char_factor)
        .sum();
    if total_width <= max_width {
        1
    } else {
        (total_width / max_width).ceil().max(1.0) as usize
    }
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn splice_utf8(source: &str, range: Range<usize>, replacement: &str) -> String {
    let start = floor_char_boundary(source, range.start);
    let end = ceil_char_boundary(source, range.end).max(start);
    let mut next = String::with_capacity(source.len() - (end - start) + replacement.len());
    next.push_str(&source[..start]);
    next.push_str(replacement);
    next.push_str(&source[end..]);
    next
}

fn apply_format_to_range(
    source: &str,
    range: Range<usize>,
    format: MarkdownFormat,
) -> (String, Range<usize>) {
    let start = range.start;
    let end = range.end;
    match format {
        MarkdownFormat::Bold => wrap_slice(source, start..end, "**", "**"),
        MarkdownFormat::Italic => wrap_slice(source, start..end, "*", "*"),
        MarkdownFormat::Strike => wrap_slice(source, start..end, "~~", "~~"),
        MarkdownFormat::Link => wrap_slice(source, start..end, "[", "](https://example.com)"),
        MarkdownFormat::Heading
        | MarkdownFormat::BulletList
        | MarkdownFormat::NumberList
        | MarkdownFormat::Quote => {
            let line_start = source[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let line_end = source[end..]
                .find('\n')
                .map(|i| end + i)
                .unwrap_or(source.len());
            let block = &source[line_start..line_end];
            let formatted = match format {
                MarkdownFormat::Heading => block
                    .split('\n')
                    .map(|line| {
                        let body = line.trim_start_matches('#').trim_start();
                        format!("## {body}")
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                MarkdownFormat::BulletList => block
                    .split('\n')
                    .map(|line| format!("- {}", strip_line_prefix(line)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                MarkdownFormat::NumberList => block
                    .split('\n')
                    .enumerate()
                    .map(|(ix, line)| format!("{}. {}", ix + 1, strip_line_prefix(line)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                MarkdownFormat::Quote => block
                    .split('\n')
                    .map(|line| format!("> {}", strip_line_prefix(line)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => unreachable!(),
            };
            let new_end = line_start + formatted.len();
            let next = splice_utf8(source, line_start..line_end, &formatted);
            (next, line_start..new_end)
        }
    }
}

fn wrap_slice(
    source: &str,
    range: Range<usize>,
    before: &str,
    after: &str,
) -> (String, Range<usize>) {
    let selected = &source[range.clone()];
    let replacement = format!("{before}{selected}{after}");
    let next = splice_utf8(source, range.clone(), &replacement);
    let inner_start = range.start + before.len();
    let inner_end = inner_start + selected.len();
    (next, inner_start..inner_end)
}

fn strip_line_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("> "))
    {
        return rest;
    }
    if let Some((prefix, body)) = trimmed.split_once(". ")
        && !prefix.is_empty()
        && prefix.chars().all(|ch| ch.is_ascii_digit())
    {
        return body;
    }
    trimmed
}

fn markdown_nonempty_lines(source: &str) -> Vec<String> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn markdown_wrap_document(source: &str, before: &str, after: &str) -> String {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        format!("{before}text{after}")
    } else {
        format!("{before}{trimmed}{after}")
    }
}

fn markdown_prefix_lines(source: &str, prefix: &str) -> String {
    let lines = markdown_nonempty_lines(source);
    if lines.is_empty() {
        return format!("{prefix}Item");
    }
    lines
        .into_iter()
        .map(|line| {
            let line = line
                .trim_start_matches("- ")
                .trim_start_matches("* ")
                .trim_start_matches("> ");
            format!("{prefix}{line}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn markdown_number_lines(source: &str) -> String {
    let lines = markdown_nonempty_lines(source);
    if lines.is_empty() {
        return "1. Item".to_string();
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(ix, line)| {
            let body = line
                .split_once(". ")
                .filter(|(prefix, _)| prefix.chars().all(|ch| ch.is_ascii_digit()))
                .map(|(_, body)| body)
                .unwrap_or(line.as_str());
            format!("{}. {}", ix + 1, body)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn markdown_set_heading(source: &str, level: usize) -> String {
    let trimmed = source.trim();
    let body = trimmed
        .trim_start_matches('#')
        .trim_start()
        .lines()
        .next()
        .unwrap_or("Heading");
    format!("{} {}", "#".repeat(level.clamp(1, 6)), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_sanitization_and_language_inference() {
        assert_eq!(
            sanitize_code_filename("dir/my file!.rs", "plain"),
            "my_file_.rs"
        );
        assert_eq!(sanitize_code_filename("..", "rust"), "code.rs");
        assert_eq!(code_language_from_filename("app.tsx"), Some("ts"));
        assert_eq!(code_language_from_filename("script.py"), Some("python"));
        assert_eq!(code_language_from_filename("notes.txt"), None);
        assert_eq!(code_language_from_filename("Makefile"), Some("make"));
        assert_eq!(code_language_from_filename("dir/CMakeLists.txt"), Some("cmake"));
        assert_eq!(code_language_from_filename("Dockerfile"), Some("dockerfile"));
        assert_eq!(code_language_from_filename("Gemfile"), Some("ruby"));
        assert_eq!(code_language_from_filename(".env"), Some("ini"));
        assert_eq!(code_language_from_filename("main.zig"), Some("zig"));
        assert_eq!(code_language_from_filename("build.ps1"), Some("powershell"));
        assert_eq!(code_language_from_filename("infra.tf"), Some("hcl"));
        assert_eq!(code_language_from_filename("Lib.hs"), Some("haskell"));
        assert_eq!(code_language_from_filename("blur.wgsl"), Some("wgsl"));
        assert_eq!(code_language_from_filename("App.kt"), Some("kotlin"));
        assert_eq!(code_language_from_filename("mix.exs"), Some("elixir"));
        assert_eq!(code_language_from_filename("schema.gql"), Some("graphql"));
        assert!(is_supported_code_filename("Makefile"));
        assert!(is_supported_code_filename("notes.txt"));
        assert!(is_supported_code_filename("app.diff"));
        assert!(!is_supported_code_filename("photo.png"));
        assert_eq!(normalize_code_language("pyi"), "python");
        assert_eq!(normalize_code_language("c#"), "csharp");
        assert_eq!(normalize_code_language("terraform"), "hcl");
        assert_eq!(code_extension_for_language("zig"), "zig");
        assert_eq!(code_extension_for_language("powershell"), "ps1");

        assert_eq!(sanitize_markdown_filename("notes", 3), "notes.md");
        assert_eq!(
            sanitize_markdown_filename("../README.markdown", 3),
            "README.markdown"
        );
        assert_eq!(sanitize_markdown_filename("", 7), "markdown-7.md");

        let mut code = CodeBlock::new("fn main() {}", "rust", "code-1.rs");
        code.set_filename("handler.ts");
        assert_eq!(code.filename.as_ref(), "handler.ts");
        assert_eq!(code.language.as_ref(), "ts");
    }

    #[test]
    fn utf8_splice_and_theme_toggle_work() {
        let mut code = CodeBlock::new("let s = \"สวัสดี\";", "rust", "hello.rs");
        let start = "let s = \"".len();
        let end = start + "สวัสดี".len();
        code.splice_code(start + 1..end - 1, "โลก");
        assert_eq!(code.code.as_ref(), "let s = \"โลก\";");

        assert_eq!(code.theme, DocumentTheme::Dark);
        code.toggle_theme();
        assert_eq!(code.theme, DocumentTheme::Light);
        assert_eq!(code.fill, DocumentTheme::Light.fill());

        let mut md = Markdown::new("# สวัสดี", "note.md");
        md.toggle_theme();
        assert_eq!(md.theme, DocumentTheme::Light);
        assert_eq!(md.text_color, DocumentTheme::Light.text_color());
    }

    #[test]
    fn markdown_formatting_supports_both_selection_and_whole_document() {
        let mut md = Markdown::new("hello world", "doc.md");
        let inner = md.apply_format(MarkdownFormat::Bold, Some(6..11)).unwrap();
        assert_eq!(md.markdown.as_ref(), "hello **world**");
        assert_eq!(inner, 8..13);

        md.set_markdown("alpha\nbeta");
        md.apply_format(MarkdownFormat::NumberList, None);
        assert_eq!(md.markdown.as_ref(), "1. alpha\n2. beta");

        md.apply_format(MarkdownFormat::BulletList, None);
        assert_eq!(md.markdown.as_ref(), "- 1. alpha\n- 2. beta");
    }

    #[test]
    fn scroll_capacity_and_preview_height_are_bounded() {
        let mut code = CodeBlock::new("1\n2\n3\n4\n5\n6\n7\n8\n9\n10", "plain", "a.txt");
        code.height = 30.0 + 24.0 + 21.0 * 3.0; // header + 2*padding + 3 lines
        assert_eq!(code.visible_line_capacity(), 3);
        assert_eq!(code.max_scroll_line(), 7);

        let md = Markdown::new("# Title\n\n```rs\nlet x = 1;\n```\n\nBody line", "a.md");
        assert!(md.estimate_preview_content_height() > md.line_height * 3.0);

        // Wrapped long lines on a narrow card must increase estimated preview height
        // so scrolling can reach the end of the document.
        let long_body = "ข้อความภาษาไทยที่ยาวมากพอที่จะต้องตัดบรรทัดหลายรอบเมื่ออยู่ในการ์ดขนาดแคบ และมี `inline_code` ปนอยู่ด้วย";
        let mut narrow = Markdown::new(long_body, "wrap.md");
        narrow.width = 360.0;
        let mut wide = Markdown::new(long_body, "wrap.md");
        wide.width = 1600.0;
        assert!(
            narrow.estimate_preview_content_height() > wide.estimate_preview_content_height(),
            "narrow card should estimate more wrapped height than wide card"
        );
        assert!(narrow.max_preview_scroll_offset() >= 0.0);

        // Long fenced code lines should also wrap inside the preview card.
        let long_code = format!("```rust\n{}\n```", "let value = very_long_function_call(); ".repeat(6));
        let mut narrow_code = Markdown::new(&long_code, "code.md");
        narrow_code.width = 360.0;
        let mut wide_code = Markdown::new(&long_code, "code.md");
        wide_code.width = 2400.0;
        assert!(
            narrow_code.estimate_preview_content_height()
                > wide_code.estimate_preview_content_height()
        );
    }
}
