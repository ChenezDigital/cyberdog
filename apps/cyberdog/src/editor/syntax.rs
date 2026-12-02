//! The languages the editor knows (by extension, shebang or fence), their comment markers and labels, and the
//! highlighting interface; adapted from DevScribe. Cyberdog builds without the
//! tree-sitter grammars, so [`Highlighter`] colours nothing yet: the editor shows plain text.
//! Copyright (c) 2026 Mark Damics
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.

use std::path::Path;


/// Syntax categories the editor colors. Coarse on purpose: one hue each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    Default,
    Keyword,
    Type,
    Function,
    Macro,
    String,
    Number,
    Comment,
    Constant,
    Attribute,
    Punctuation,
}

/// A language this editor knows how to color, from the file name or extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Rust,
    Json,
    Toml,
    Java,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Cpp,
    Yaml,
    Xml,
    Html,
    Ini,
    Markdown,
    Kotlin,
    Swift,
    Php,
    CSharp,
    Powershell,
    Css,
    Scss,
    Vue,
    Batch,
    Make,
    Dockerfile,
    Bash,
    Fish,
    Go,
    Ruby,
    Lua,
    Sql,
    Perl,
    R,
    Haskell,
    Elixir,
    Erlang,
    Zig,
    Nix,
    GraphQl,
    Proto,
    Diff,
    Scala,
    OCaml,
    Dart,
    Hcl,
    CMake,
    C,
    Groovy,
    ObjC,
    Solidity,
    Verilog,
    Fortran,
    Asm,
    Julia,
    Nginx,
    Awk,
    Jq,
    Vim,
    Zsh,
    Clojure,
    Elm,
    FSharp,
    D,
    Cobol,
    Ada,
    Glsl,
    Kdl,
    Ron,
    Meson,
    Ninja,
    Just,
    Starlark,
    Thrift,
    Capnp,
    Dot,
    Elisp,
    CommonLisp,
    Scheme,
    Vb,
    Typst,
    DeviceTree,
    SshConfig,
    Vhdl,
}

impl Language {
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Some(Language::Rust),
            "sh" | "bash" | "ksh" | "dash" | "ash" | "bats" | "ebuild" | "eclass" => Some(Language::Bash),
            "fish" => Some(Language::Fish),
            "go" => Some(Language::Go),
            "rb" | "rake" | "gemspec" | "ru" | "rbw" => Some(Language::Ruby),
            "lua" | "rockspec" => Some(Language::Lua),
            "sql" | "ddl" | "dml" | "pgsql" | "psql" => Some(Language::Sql),
            "pl" | "pm" | "pod" | "t" | "psgi" => Some(Language::Perl),
            "r" | "rprofile" => Some(Language::R),
            "hs" | "lhs" => Some(Language::Haskell),
            "ex" | "exs" | "heex" => Some(Language::Elixir),
            "erl" | "hrl" | "escript" => Some(Language::Erlang),
            "zig" | "zon" => Some(Language::Zig),
            "nix" => Some(Language::Nix),
            "graphql" | "gql" | "graphqls" => Some(Language::GraphQl),
            "proto" => Some(Language::Proto),
            "diff" | "patch" | "rej" => Some(Language::Diff),
            "scala" | "sc" | "sbt" => Some(Language::Scala),
            "ml" | "mli" | "mll" | "mly" => Some(Language::OCaml),
            "dart" => Some(Language::Dart),
            "hcl" | "tf" | "tfvars" | "nomad" => Some(Language::Hcl),
            "cmake" => Some(Language::CMake),
            "c" | "i" => Some(Language::C),
            "groovy" | "gradle" | "gvy" | "gy" | "gsh" | "jenkinsfile" => Some(Language::Groovy),
            "m" | "mm" => Some(Language::ObjC),
            "sol" => Some(Language::Solidity),
            "v" | "vh" | "sv" | "svh" => Some(Language::Verilog),
            "f" | "for" | "f77" | "f90" | "f95" | "f03" | "f08" | "fpp" => Some(Language::Fortran),
            "asm" | "s" | "nasm" | "a51" => Some(Language::Asm),
            "jl" => Some(Language::Julia),
            "nginx" | "nginxconf" => Some(Language::Nginx),
            "awk" | "gawk" | "mawk" => Some(Language::Awk),
            "jq" => Some(Language::Jq),
            "vim" | "vimrc" => Some(Language::Vim),
            "zsh" => Some(Language::Zsh),
            "clj" | "cljs" | "cljc" | "edn" | "bb" => Some(Language::Clojure),
            "elm" => Some(Language::Elm),
            "fs" | "fsi" | "fsx" => Some(Language::FSharp),
            "d" | "di" => Some(Language::D),
            "cob" | "cbl" | "cpy" => Some(Language::Cobol),
            "adb" | "ads" | "ada" => Some(Language::Ada),
            "glsl" | "vert" | "frag" | "geom" | "comp" | "tesc" | "tese" => Some(Language::Glsl),
            "kdl" => Some(Language::Kdl),
            "ron" => Some(Language::Ron),
            "meson" => Some(Language::Meson),
            "ninja" => Some(Language::Ninja),
            "just" => Some(Language::Just),
            "bzl" | "star" | "bazel" => Some(Language::Starlark),
            "thrift" => Some(Language::Thrift),
            "capnp" => Some(Language::Capnp),
            "dot" | "gv" => Some(Language::Dot),
            "el" => Some(Language::Elisp),
            "lisp" | "lsp" | "cl" | "asd" => Some(Language::CommonLisp),
            "scm" | "ss" | "sld" | "sls" | "rkt" => Some(Language::Scheme),
            "vb" | "vbs" | "bas" | "frm" => Some(Language::Vb),
            "typ" => Some(Language::Typst),
            "dts" | "dtsi" | "overlay" => Some(Language::DeviceTree),
            "vhd" | "vhdl" => Some(Language::Vhdl),
            "json" | "jsonc" | "json5" | "jsonl" | "ndjson" | "geojson" | "topojson" | "webmanifest" | "har" | "ipynb" | "code-workspace" => {
                Some(Language::Json)
            }
            "toml" => Some(Language::Toml),
            "java" => Some(Language::Java),
            "py" | "pyi" => Some(Language::Python),
            "js" | "mjs" | "cjs" | "jsx" => Some(Language::JavaScript),
            "ts" | "mts" | "cts" => Some(Language::TypeScript),
            "tsx" => Some(Language::Tsx),
            "cpp" | "cc" | "cxx" | "c++" | "h" | "hh" | "hpp" | "hxx" | "ino" | "cu" | "cuh" => Some(Language::Cpp),
            "yml" | "yaml" => Some(Language::Yaml),
            "xml" | "xsd" | "xsl" | "xslt" | "plist" | "svg" | "csproj" | "vcxproj" | "props" | "targets" | "nuspec" | "resx" | "xaml" => {
                Some(Language::Xml)
            }
            "html" | "htm" | "xhtml" | "shtml" => Some(Language::Html),
            "ini" | "cfg" | "conf" | "properties" => Some(Language::Ini),
            "md" | "markdown" => Some(Language::Markdown),
            "kt" | "kts" => Some(Language::Kotlin),
            "swift" => Some(Language::Swift),
            "php" | "phtml" | "php3" | "php4" | "php5" | "phpt" => Some(Language::Php),
            "cs" => Some(Language::CSharp),
            "ps1" | "psm1" | "psd1" => Some(Language::Powershell),
            "css" => Some(Language::Css),
            "scss" | "sass" => Some(Language::Scss),
            "vue" => Some(Language::Vue),
            "bat" | "cmd" => Some(Language::Batch),
            "mk" | "mak" | "make" => Some(Language::Make),
            "dockerfile" => Some(Language::Dockerfile),
            "config" | "slnx" => Some(Language::Xml),
            _ => None,
        }
    }

    /// Language a Markdown fence names: by its extension (`rs`) or its name (`rust`).
    pub fn from_fence(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        Self::from_extension(&name).or_else(|| {
            let ext = match name.as_str() {
                "python" | "python3" => "py",
                "rust" => "rs",
                "javascript" | "node" => "js",
                "typescript" => "ts",
                "shell" | "console" | "shellsession" => "sh",
                "ruby" => "rb",
                "csharp" | "c#" => "cs",
                "c++" => "cpp",
                "golang" => "go",
                "kotlin" => "kt",
                "powershell" | "pwsh" => "ps1",
                "html5" | "xhtml" => "html",
                "docker" => "dockerfile",
                "makefile" => "mk",
                "terraform" => "tf",
                "objective-c" | "objc" => "m",
                "haskell" => "hs",
                "elixir" => "ex",
                "erlang" => "erl",
                "perl" => "pl",
                "batch" => "bat",
                _ => return None,
            };
            Self::from_extension(ext)
        })
    }

    /// Language for a path. File names win over extensions, so `Makefile` and `Dockerfile`
    /// color even though they have none. An extensionless script is recognized from its shebang.
    pub fn from_path(path: &Path, head: &str) -> Option<Self> {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        // `.babelrc`, `.eslintrc`…: JSON without an extension.
        if super::json::kind_of(path).is_some() {
            return Some(Language::Json);
        }
        match name.as_str() {
            "dockerfile" | "containerfile" => return Some(Language::Dockerfile),
            "makefile" | "gnumakefile" => return Some(Language::Make),
            "composer.lock" => return Some(Language::Json),
            "cargo.lock" => return Some(Language::Toml),
            "gemfile" | "rakefile" | "guardfile" | "podfile" | "vagrantfile" | "brewfile" | "fastfile" => return Some(Language::Ruby),
            "cmakelists.txt" => return Some(Language::CMake),
            "jenkinsfile" => return Some(Language::Groovy),
            ".zshrc" | ".zshenv" | ".zprofile" | ".zlogin" | ".zlogout" => return Some(Language::Zsh),
            ".bashrc" | ".bash_profile" | ".bash_logout" | ".bash_aliases" | ".profile" | ".kshrc" | "pkgbuild" | "apkbuild" => {
                return Some(Language::Bash);
            }
            "meson.build" | "meson_options.txt" | "meson.options" => return Some(Language::Meson),
            "justfile" | ".justfile" => return Some(Language::Just),
            "build" | "build.bazel" | "workspace" | "workspace.bazel" | "module.bazel" | "tiltfile" => return Some(Language::Starlark),
            "ssh_config" | "sshd_config" => return Some(Language::SshConfig),
            ".vimrc" | "_vimrc" | ".gvimrc" | ".exrc" => return Some(Language::Vim),
            "nginx.conf" => return Some(Language::Nginx),
            "go.mod" | "go.sum" | "go.work" => return Some(Language::Go),
            _ => {}
        }
        if let Some(ext) = path.extension().and_then(|ext| ext.to_str())
            && let Some(language) = Self::from_extension(ext)
        {
            return Some(language);
        }
        if path.extension().is_none() { shebang_language(head) } else { None }
    }

    /// The single-line comment marker, when the language has one.
    pub fn line_comment(self) -> Option<&'static str> {
        match self {
            Language::Rust
            | Language::Java
            | Language::JavaScript
            | Language::TypeScript
            | Language::Tsx
            | Language::Cpp
            | Language::Kotlin
            | Language::Swift
            | Language::Php
            | Language::CSharp
            | Language::Scss => Some("//"),
            Language::Python | Language::Toml | Language::Yaml | Language::Ini | Language::Powershell | Language::Make | Language::Dockerfile => {
                Some("#")
            }
            Language::Batch => Some("::"),
            Language::Go
            | Language::Zig
            | Language::Proto
            | Language::Scala
            | Language::Dart
            | Language::C
            | Language::Groovy
            | Language::ObjC
            | Language::Solidity
            | Language::Verilog => Some("//"),
            Language::Bash
            | Language::Fish
            | Language::Ruby
            | Language::Perl
            | Language::R
            | Language::Elixir
            | Language::Nix
            | Language::GraphQl
            | Language::CMake
            | Language::Hcl
            | Language::Julia
            | Language::Nginx
            | Language::Awk
            | Language::Jq => Some("#"),
            Language::Lua | Language::Sql | Language::Haskell => Some("--"),
            Language::Erlang => Some("%"),
            Language::Fortran => Some("!"),
            Language::Zsh | Language::Meson | Language::Ninja | Language::Just | Language::Starlark | Language::Capnp | Language::SshConfig => {
                Some("#")
            }
            Language::Clojure | Language::Elisp | Language::CommonLisp | Language::Scheme => Some(";"),
            Language::Elm | Language::Ada | Language::Vhdl => Some("--"),
            Language::FSharp
            | Language::D
            | Language::Glsl
            | Language::Kdl
            | Language::Ron
            | Language::Thrift
            | Language::Dot
            | Language::Typst
            | Language::DeviceTree => Some("//"),
            Language::Cobol => Some("*>"),
            Language::Vb => Some("'"),
            Language::Asm => Some(";"),
            Language::Vim => Some("\""),
            Language::Json
            | Language::Xml
            | Language::Html
            | Language::Markdown
            | Language::Css
            | Language::Vue
            | Language::Diff
            | Language::OCaml => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Language::Rust => "Rust source",
            Language::Json => "JSON",
            Language::Toml => "TOML",
            Language::Java => "Java source",
            Language::Python => "Python source",
            Language::JavaScript => "JavaScript",
            Language::TypeScript => "TypeScript",
            Language::Tsx => "TSX",
            Language::Cpp => "C++ source",
            Language::Yaml => "YAML",
            Language::Xml => "XML",
            Language::Html => "HTML",
            Language::Ini => "Configuration",
            Language::Markdown => "Markdown",
            Language::Kotlin => "Kotlin",
            Language::Swift => "Swift",
            Language::Php => "PHP",
            Language::CSharp => "C#",
            Language::Powershell => "PowerShell",
            Language::Css => "CSS",
            Language::Scss => "SCSS",
            Language::Vue => "Vue",
            Language::Batch => "Batch file",
            Language::Make => "Makefile",
            Language::Dockerfile => "Dockerfile",
            Language::Bash => "Shell script",
            Language::Fish => "Fish script",
            Language::Go => "Go source",
            Language::Ruby => "Ruby source",
            Language::Lua => "Lua source",
            Language::Sql => "SQL",
            Language::Perl => "Perl source",
            Language::R => "R source",
            Language::Haskell => "Haskell source",
            Language::Elixir => "Elixir source",
            Language::Erlang => "Erlang source",
            Language::Zig => "Zig source",
            Language::Nix => "Nix expression",
            Language::GraphQl => "GraphQL",
            Language::Proto => "Protocol Buffers",
            Language::Diff => "Patch",
            Language::Scala => "Scala source",
            Language::OCaml => "OCaml source",
            Language::Dart => "Dart source",
            Language::Hcl => "HCL / Terraform",
            Language::CMake => "CMake",
            Language::C => "C source",
            Language::Groovy => "Groovy source",
            Language::ObjC => "Objective-C source",
            Language::Solidity => "Solidity",
            Language::Verilog => "Verilog",
            Language::Fortran => "Fortran source",
            Language::Asm => "Assembly",
            Language::Julia => "Julia source",
            Language::Nginx => "nginx configuration",
            Language::Awk => "AWK script",
            Language::Jq => "jq filter",
            Language::Vim => "Vim script",
            Language::Zsh => "Zsh script",
            Language::Clojure => "Clojure source",
            Language::Elm => "Elm source",
            Language::FSharp => "F# source",
            Language::D => "D source",
            Language::Cobol => "COBOL source",
            Language::Ada => "Ada source",
            Language::Glsl => "GLSL shader",
            Language::Kdl => "KDL",
            Language::Ron => "RON",
            Language::Meson => "Meson build",
            Language::Ninja => "Ninja build",
            Language::Just => "justfile",
            Language::Starlark => "Starlark",
            Language::Thrift => "Thrift",
            Language::Capnp => "Cap'n Proto",
            Language::Dot => "Graphviz",
            Language::Elisp => "Emacs Lisp",
            Language::CommonLisp => "Common Lisp",
            Language::Scheme => "Scheme source",
            Language::Vb => "Visual Basic",
            Language::Typst => "Typst",
            Language::DeviceTree => "Devicetree",
            Language::SshConfig => "SSH configuration",
            Language::Vhdl => "VHDL",
        }
    }
}

/// Interpreter named by `#!/usr/bin/env php` or `#!/bin/php`.
fn shebang_language(head: &str) -> Option<Language> {
    let line = head.lines().next()?.trim();
    let rest = line.strip_prefix("#!")?.trim();
    let program = rest.split_whitespace().next_back()?.rsplit('/').next()?;
    match program {
        "php" => Some(Language::Php),
        p if p == "python" || p.starts_with("python3") || p == "python2" => Some(Language::Python),
        "node" | "nodejs" | "deno" | "bun" => Some(Language::JavaScript),
        "sh" | "bash" | "ksh" | "dash" | "ash" => Some(Language::Bash),
        "zsh" => Some(Language::Zsh),
        "fish" => Some(Language::Fish),
        "ruby" => Some(Language::Ruby),
        "perl" | "perl5" => Some(Language::Perl),
        "lua" | "luajit" => Some(Language::Lua),
        "rscript" | "Rscript" => Some(Language::R),
        "elixir" => Some(Language::Elixir),
        "escript" => Some(Language::Erlang),
        "julia" => Some(Language::Julia),
        "awk" | "gawk" | "mawk" => Some(Language::Awk),
        "jq" => Some(Language::Jq),
        "runhaskell" | "runghc" => Some(Language::Haskell),
        "groovy" => Some(Language::Groovy),
        "scala" => Some(Language::Scala),
        "pwsh" => Some(Language::Powershell),
        _ => None,
    }
}

/// One colored range, in bytes, non-overlapping and in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: HighlightKind,
}

/// The highlighting the editor asks for. Without grammars it finds nothing to colour: every span is the default.
#[derive(Default)]
pub struct Highlighter;

impl Highlighter {
    pub fn new() -> Self {
        Self
    }

    /// Coloured ranges for `source`: none, as no grammar is built in.
    pub fn highlight(&mut self, _language: Language, _source: &str) -> Vec<Span> {
        Vec::new()
    }
}
