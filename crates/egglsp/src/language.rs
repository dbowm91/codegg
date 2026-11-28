pub fn extension_to_language_id(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "rs" => Some("rust"),
        "go" => Some("go"),
        "py" => Some("python"),
        "pyw" => Some("python"),
        "pyx" => Some("python"),
        "js" => Some("javascript"),
        "jsx" => Some("javascriptreact"),
        "ts" => Some("typescript"),
        "tsx" => Some("typescriptreact"),
        "java" => Some("java"),
        "kt" => Some("kotlin"),
        "kts" => Some("kotlin"),
        "c" => Some("c"),
        "h" => Some("c"),
        "cpp" => Some("cpp"),
        "cc" => Some("cpp"),
        "cxx" => Some("cpp"),
        "hpp" => Some("cpp"),
        "hxx" => Some("cpp"),
        "cs" => Some("csharp"),
        "php" => Some("php"),
        "rb" => Some("ruby"),
        "swift" => Some("swift"),
        "m" => Some("objective-c"),
        "mm" => Some("objective-cpp"),
        "lua" => Some("lua"),
        "pl" => Some("perl"),
        "pm" => Some("perl"),
        "raku" => Some("raku"),
        "hs" => Some("haskell"),
        "lhs" => Some("haskell"),
        "scala" => Some("scala"),
        "sc" => Some("scala"),
        "dart" => Some("dart"),
        "ex" => Some("elixir"),
        "exs" => Some("elixir"),
        "erl" => Some("erlang"),
        "hrl" => Some("erlang"),
        "clj" => Some("clojure"),
        "cljs" => Some("clojure"),
        "cljc" => Some("clojure"),
        "vue" => Some("vue"),
        "svelte" => Some("svelte"),
        "html" => Some("html"),
        "htm" => Some("html"),
        "css" => Some("css"),
        "scss" => Some("scss"),
        "sass" => Some("sass"),
        "less" => Some("less"),
        "json" => Some("json"),
        "jsonc" => Some("jsonc"),
        "yaml" => Some("yaml"),
        "yml" => Some("yaml"),
        "toml" => Some("toml"),
        "xml" => Some("xml"),
        "sh" => Some("shellscript"),
        "bash" => Some("shellscript"),
        "zsh" => Some("shellscript"),
        "fish" => Some("shellscript"),
        "ps1" => Some("powershell"),
        "psm1" => Some("powershell"),
        "psd1" => Some("powershell"),
        "sql" => Some("sql"),
        "graphql" => Some("graphql"),
        "gql" => Some("graphql"),
        "proto" => Some("proto"),
        "tf" => Some("terraform"),
        "tfvars" => Some("terraform"),
        "dockerfile" => Some("dockerfile"),
        "md" => Some("markdown"),
        "r" => Some("r"),
        "zig" => Some("zig"),
        "nim" => Some("nim"),
        "v" => Some("v"),
        "sol" => Some("solidity"),
        "makefile" => Some("makefile"),
        "cmake" => Some("cmake"),
        _ => None,
    }
}

pub fn language_id_to_server_id(lang_id: &str) -> Option<&'static str> {
    crate::server::find_server_for_language(lang_id).map(|def| def.id)
}

const SPECIAL_FILENAMES: &[(&str, &str)] =
    &[("Dockerfile", "dockerfile"), ("Makefile", "makefile")];

pub fn detect_language(path: &str) -> Option<&'static str> {
    let filename = path.rsplit('/').next().unwrap_or(path);
    let filename = filename.rsplit('\\').next().unwrap_or(filename);

    if let Some((_, language_id)) = SPECIAL_FILENAMES
        .iter()
        .find(|(special, _)| filename.eq_ignore_ascii_case(special))
    {
        return Some(language_id);
    }

    let (_, ext) = filename.rsplit_once('.')?;
    extension_to_language_id(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_rust() {
        assert_eq!(extension_to_language_id("rs"), Some("rust"));
    }

    #[test]
    fn extension_python() {
        assert_eq!(extension_to_language_id("py"), Some("python"));
    }

    #[test]
    fn extension_unknown() {
        assert!(extension_to_language_id("unknown_xyz").is_none());
    }

    #[test]
    fn language_to_server() {
        assert_eq!(language_id_to_server_id("rust"), Some("rust-analyzer"));
        assert_eq!(language_id_to_server_id("go"), Some("gopls"));
    }

    #[test]
    fn detect_language_with_path() {
        assert_eq!(detect_language("src/main.rs"), Some("rust"));
        assert_eq!(detect_language("a/b/c.py"), Some("python"));
    }

    #[test]
    fn detect_language_special_filenames_are_ascii_case_insensitive_and_authoritative() {
        for (filename, language, server) in [
            ("Dockerfile", "dockerfile", "dockerfile-language-server"),
            ("Makefile", "makefile", "makefile-language-server"),
        ] {
            assert_eq!(detect_language(filename), Some(language));
            assert_eq!(
                language_id_to_server_id(language),
                Some(server),
                "special filename must route through the canonical server mapping"
            );
            assert_eq!(
                detect_language(&filename.to_ascii_uppercase()),
                Some(language)
            );
            assert_eq!(
                detect_language(&filename.to_ascii_lowercase()),
                Some(language)
            );
        }
        assert_eq!(detect_language("/repo/DoCkErFiLe"), Some("dockerfile"));
        assert_eq!(detect_language(r"C:\repo\mAkEfIlE"), Some("makefile"));
        assert_eq!(detect_language("GNUmakefile"), None);
    }

    #[test]
    fn detect_language_extensions_are_ascii_case_insensitive() {
        assert_eq!(detect_language("src/Main.RS"), Some("rust"));
        assert_eq!(detect_language("src/module.Py"), Some("python"));
        assert_eq!(
            detect_language(r"C:\repo\thing.TSX"),
            Some("typescriptreact")
        );
        assert_eq!(
            language_id_to_server_id("typescriptreact"),
            Some("typescript-language-server")
        );
        assert_eq!(detect_language("src/source.R"), Some("r"));
        assert_eq!(detect_language("src/unknown.EXT"), None);
    }
}
