// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The `sovrel-addon new` templates (`templates/`). Placeholders are `{{slug}}`, `{{name}}`,
//! `{{crate}}`, `{{wit_version}}` and, in the README, `{{lang}}`, `{{code_file}}` and
//! `{{setup}}`. Made files carry no Sovrel license header: they're the author's.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lang {
    Rust,
    TypeScript,
}

impl Lang {
    pub fn label(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::TypeScript => "TypeScript",
        }
    }
}

const COMMON: &[(&str, &str)] = &[
    (
        "addon.toml",
        include_str!("../templates/common/addon.toml.tmpl"),
    ),
    (
        "ui/home.html",
        include_str!("../templates/common/ui/home.html.tmpl"),
    ),
    (
        "ui/app.js",
        include_str!("../templates/common/ui/app.js.tmpl"),
    ),
    (
        "ui/style.css",
        include_str!("../templates/common/ui/style.css.tmpl"),
    ),
    (
        ".gitignore",
        include_str!("../templates/common/gitignore.tmpl"),
    ),
    (
        "README.md",
        include_str!("../templates/common/README.md.tmpl"),
    ),
];

const RUST: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        include_str!("../templates/rust/Cargo.toml.tmpl"),
    ),
    (
        "src/lib.rs",
        include_str!("../templates/rust/src/lib.rs.tmpl"),
    ),
];

const TS: &[(&str, &str)] = &[
    (
        "package.json",
        include_str!("../templates/ts/package.json.tmpl"),
    ),
    (
        "tsconfig.json",
        include_str!("../templates/ts/tsconfig.json.tmpl"),
    ),
    (
        "src/addon.ts",
        include_str!("../templates/ts/src/addon.ts.tmpl"),
    ),
];

/// `zkill-feed` as "Zkill Feed".
pub fn title(slug: &str) -> String {
    slug.split('-')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every file of a new add-on, by path.
pub fn files(lang: Lang, slug: &str, name: &str) -> Vec<(String, String)> {
    let (code_file, setup) = match lang {
        Lang::Rust => (
            "`src/lib.rs`",
            "Needs Rust and its WebAssembly target: `rustup target add wasm32-wasip2`.",
        ),
        Lang::TypeScript => (
            "`src/addon.ts`",
            "Needs Node.js 20 or newer. `sovrel-addon build` runs `npm install` the first time.",
        ),
    };
    let fill = |text: &str| {
        text.replace("{{slug}}", slug)
            .replace("{{name}}", name)
            .replace("{{crate}}", &format!("sovrel-addon-{slug}"))
            .replace("{{wit_version}}", crate::wit_version())
            .replace("{{lang}}", lang.label())
            .replace("{{code_file}}", code_file)
            .replace("{{setup}}", setup)
    };
    let own = match lang {
        Lang::Rust => RUST,
        Lang::TypeScript => TS,
    };
    let mut out: Vec<(String, String)> = COMMON
        .iter()
        .chain(own)
        .map(|(path, text)| (path.to_string(), fill(text)))
        .collect();
    out.push(("wit/sovrel-addon.wit".into(), crate::WIT.to_string()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_placeholder_is_filled_and_the_manifest_is_valid() {
        for lang in [Lang::Rust, Lang::TypeScript] {
            let files = files(lang, "zkill-feed", "zKill feed");
            for (path, text) in &files {
                assert!(!text.contains("{{"), "{path} has an unfilled placeholder");
            }
            let manifest = &files.iter().find(|(p, _)| p == "addon.toml").unwrap().1;
            let m: crate::package::Manifest = toml::from_str(manifest).unwrap();
            crate::package::validate(&m).unwrap();
            assert_eq!(m.slug, "zkill-feed");
        }
        assert_eq!(title("zkill-feed"), "Zkill Feed");
    }
}
