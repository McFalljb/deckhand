//! v1's table of languages (src/syntax/syntax.odin LANGUAGES): names, grammar, highlight queries.
use tree_sitter_language::LanguageFn;
macro_rules! q { ($g:literal) => { include_str!(concat!(env!("U1_GRAMMARS"), "/", $g, "/queries/highlights.scm")) } }
const JSX: &str = include_str!(concat!(env!("U1_GRAMMARS"), "/javascript/queries/highlights-jsx.scm"));
pub struct Lang { pub name: &'static str, pub f: LanguageFn, pub queries: &'static [&'static str], pub line: &'static str }
macro_rules! langs { ($($(#[$m:meta])* $n:literal $f:ident [$($q:expr),*] $l:literal;)*) => {
    unsafe extern "C" { $($(#[$m])* fn $f() -> *const ();)* }
    pub static LANGS: &[Lang] = &[$($(#[$m])* Lang { name: $n, f: unsafe { LanguageFn::from_raw($f) }, queries: &[$($q),*], line: $l },)*];
} }
langs! {
    "c" tree_sitter_c [q!("c")] "int add(int a) { return a + 1; }\n";
    #[cfg(not(feature = "no-big3"))] "odin" tree_sitter_odin [q!("odin")] "package a\nadd :: proc(a: int) -> int { return a + 1 }\n";
    "javascript" tree_sitter_javascript [q!("javascript"), JSX] "function add(a) { return a + 1 }\n";
    "typescript" tree_sitter_typescript [q!("javascript"), q!("typescript")] "function add(a: number): number { return a + 1 }\n";
    "tsx" tree_sitter_tsx [q!("javascript"), JSX, q!("typescript")] "function Add() { return <b>1</b> }\n";
    "json" tree_sitter_json [q!("json")] "{\"a\": [1, true]}\n";
    "markdown" tree_sitter_markdown [q!("markdown")] "# Title\n\ntext\n";
    "python" tree_sitter_python [q!("python")] "def add(a):\n    return a + 1\n";
    "go" tree_sitter_go [q!("go")] "package a\nfunc add(a int) int { return a + 1 }\n";
    "rust" tree_sitter_rust [q!("rust")] "fn add(a: u32) -> u32 { a + 1 }\n";
    "shell" tree_sitter_bash [q!("bash")] "add() { echo $(($1 + 1)); }\n";
    "yaml" tree_sitter_yaml [q!("yaml")] "a: [1, 2]\n";
    "toml" tree_sitter_toml [q!("toml")] "[a]\nb = 1\n";
    #[cfg(not(feature = "no-big3"))] "cpp" tree_sitter_cpp [q!("c"), q!("cpp")] "class A { int add(int a) { return a + 1; } };\n";
    #[cfg(not(feature = "no-big3"))] "objc" tree_sitter_objc [q!("c"), q!("objc")] "@interface A\n- (int)add:(int)a;\n@end\n";
    "html" tree_sitter_html [q!("html")] "<p class=\"a\">b</p>\n";
    "css" tree_sitter_css [q!("css")] "a { color: red; }\n";
    "lua" tree_sitter_lua [q!("lua")] "function add(a) return a + 1 end\n";
    "zig" tree_sitter_zig [q!("zig")] "fn add(a: u32) u32 { return a + 1; }\n";
    "make" tree_sitter_make [q!("make")] "all: a\n\techo b\n";
    "dockerfile" tree_sitter_dockerfile [q!("dockerfile")] "FROM a:1\nRUN b\n";
    "ini" tree_sitter_ini [q!("ini")] "[a]\nb=1\n";
}
