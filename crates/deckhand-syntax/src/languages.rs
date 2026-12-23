//! The vendored grammars, and which files and fences they are for.

use tree_sitter::ffi::TSLanguage;

macro_rules! highlights {
    ($grammar:literal) => {
        include_str!(concat!("../../../vendor/tree-sitter/grammars/", $grammar, "/queries/highlights.scm"))
    };
}

const JSX: &str = include_str!("../../../vendor/tree-sitter/grammars/javascript/queries/highlights-jsx.scm");

/// A language there is a grammar for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Language(u8);

pub(crate) struct Grammar {
    name: &'static str,
    /// Extensions and whole file names, in lower case.
    files: &'static [&'static str],
    parser: unsafe extern "C" fn() -> *const TSLanguage,
    /// Read as one: a later pattern wins. A grammar that extends another one needs that one's too.
    pub(crate) highlights: &'static [&'static str],
}

macro_rules! grammars {
    ($($name:literal $parser:ident [$($highlights:expr),+] $files:expr;)+) => {
        unsafe extern "C" { $(fn $parser() -> *const TSLanguage;)+ }
        pub(crate) static GRAMMARS: [Grammar; [$($name),+].len()] = [$(Grammar { name: $name, files: &$files, parser: $parser, highlights: &[$($highlights),+] }),+];
    };
}

grammars! {
    "c" tree_sitter_c [highlights!("c")] [".c", ".h"];
    "odin" tree_sitter_odin [highlights!("odin")] [".odin"];
    "javascript" tree_sitter_javascript [highlights!("javascript"), JSX] [".js", ".mjs", ".cjs", ".jsx"];
    "typescript" tree_sitter_typescript [highlights!("javascript"), highlights!("typescript")] [".ts", ".mts", ".cts"];
    "tsx" tree_sitter_tsx [highlights!("javascript"), JSX, highlights!("tsx")] [".tsx"];
    "json" tree_sitter_json [highlights!("json")] [".json", ".jsonc", ".json5"];
    "markdown" tree_sitter_markdown [highlights!("markdown")] [".md", ".markdown", ".mdx"];
    "python" tree_sitter_python [highlights!("python")] [".py", ".pyi", ".pyw"];
    "go" tree_sitter_go [highlights!("go")] [".go"];
    "rust" tree_sitter_rust [highlights!("rust")] [".rs"];
    "shell" tree_sitter_bash [highlights!("bash")] [".sh", ".bash", ".zsh", ".bashrc", ".zshrc", ".profile", ".zprofile", ".envrc"];
    "yaml" tree_sitter_yaml [highlights!("yaml")] [".yml", ".yaml"];
    "toml" tree_sitter_toml [highlights!("toml")] [".toml"];
    "cpp" tree_sitter_cpp [highlights!("c"), highlights!("cpp")] [".cpp", ".cc", ".cxx", ".c++", ".hpp", ".hh", ".hxx", ".h++", ".ipp", ".inl"];
    "objc" tree_sitter_objc [highlights!("c"), highlights!("objc")] [".m", ".mm"];
    "html" tree_sitter_html [highlights!("html")] [".html", ".htm", ".xhtml"];
    "css" tree_sitter_css [highlights!("css")] [".css"];
    "lua" tree_sitter_lua [highlights!("lua")] [".lua"];
    "zig" tree_sitter_zig [highlights!("zig")] [".zig", ".zon"];
    "make" tree_sitter_make [highlights!("make")] ["makefile", "gnumakefile", ".mk", ".mak"];
    "dockerfile" tree_sitter_dockerfile [highlights!("dockerfile")] ["dockerfile", "containerfile", ".dockerfile"];
    "ini" tree_sitter_ini [highlights!("ini")] [".ini", ".editorconfig", ".gitconfig"];
}

const fn position(name: &str) -> Language {
    let mut i = 0;
    while i < GRAMMARS.len() {
        if same(GRAMMARS[i].name, name) {
            return Language(i as u8);
        }
        i += 1;
    }
    panic!("no grammar has this name");
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < a.len() && i < b.len() && a[i] == b[i] {
        i += 1;
    }
    i == a.len() && i == b.len()
}

impl Language {
    pub(crate) const MARKDOWN: Language = position("markdown");
    pub(crate) const YAML: Language = position("yaml");
    const DOCKERFILE: Language = position("dockerfile");
    const MAKE: Language = position("make");

    pub fn all() -> impl Iterator<Item = Language> {
        (0..GRAMMARS.len()).map(|i| Language(i as u8))
    }

    pub fn name(self) -> &'static str {
        GRAMMARS[self.index()].name
    }

    pub fn from_name(name: &str) -> Option<Language> {
        Language::all().find(|language| language.name() == name)
    }

    /// By the file's name alone; `None` is plain text.
    pub fn for_path(path: &str) -> Option<Language> {
        let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
        let extension = name.rfind('.').map_or("", |dot| &name[dot..]);
        let known = Language::all().find(|language| GRAMMARS[language.index()].files.iter().any(|file| *file == extension || *file == name));
        // Dockerfile.dev, Makefile.local
        known.or_else(|| match name.split_once('.')?.0 {
            "dockerfile" | "containerfile" => Some(Language::DOCKERFILE),
            "makefile" => Some(Language::MAKE),
            _ => None,
        })
    }

    /// By what follows the opening fence of a Markdown code block: a name or an extension, then anything.
    pub fn for_fence(info: &str) -> Option<Language> {
        let word = info.split([' ', '\t', '{', ',']).next().unwrap_or(info).to_lowercase();
        let name = match word.as_str() {
            "" => return None,
            "golang" => "go",
            "node" => "javascript",
            "python3" => "python",
            "console" | "shell-session" | "shellscript" => "shell",
            "objective-c" | "objectivec" | "objective-c++" | "objc++" => "objc",
            "docker" => "dockerfile",
            other => other,
        };
        Language::from_name(name).or_else(|| Language::for_path(name)).or_else(|| Language::for_path(&format!("x.{name}")))
    }

    /// Whether a long chain of operators costs Tree-sitter seconds: measured for each grammar, with 512 KiB of them.
    pub(crate) fn operators_nest(self) -> bool {
        matches!(self.name(), "go" | "javascript" | "rust" | "tsx" | "typescript" | "zig")
    }

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }

    pub(crate) fn grammar(self) -> tree_sitter::Language {
        // SAFETY: a grammar's function only returns the address of its table, which is constant and never freed.
        unsafe { tree_sitter::Language::from_raw((GRAMMARS[self.index()].parser)()) }
    }
}
