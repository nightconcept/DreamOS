//! Generates `drsh::theme` from `web/theme/tokyo-night.json`, the only place
//! where colors are defined. The output goes to `$OUT_DIR/theme.rs`.
#![allow(
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a build script: it reads and writes files at compile time, and a panic on our own JSON is a build error"
)]

use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::Value;

const JSON: &str = "../../web/theme/tokyo-night.json";

fn main() {
    println!("cargo:rerun-if-changed={JSON}");
    println!("cargo:rerun-if-changed=build.rs");
    let text = std::fs::read_to_string(JSON).unwrap_or_else(|e| panic!("cannot read {JSON}: {e}"));
    let json: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad {JSON}: {e}"));
    let mut out = String::new();
    roles(&mut out, &json["roles"]);
    themes(&mut out, &json["themes"]);
    let dest =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("theme.rs");
    std::fs::write(&dest, out).unwrap_or_else(|e| panic!("cannot write {}: {e}", dest.display()));
    write_own_source_for_sys_src();
}

fn write_own_source_for_sys_src() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let root = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"),
    );
    let mut files = vec!["Cargo.toml".to_owned(), "build.rs".to_owned()];
    walk(&root, "src", &mut files);
    files.sort();
    let mut out = String::from(
        "/// The source of drsh: each file's path in the crate and its text.\npub const SOURCES: &[(&str, &str)] = &[\n",
    );
    for file in files {
        let full = root.join(&file);
        let _ = writeln!(
            out,
            "    ({file:?}, include_str!({:?})),",
            full.display().to_string()
        );
    }
    out.push_str("];\n");
    let dest =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("sources.rs");
    std::fs::write(&dest, out).unwrap_or_else(|e| panic!("cannot write {}: {e}", dest.display()));
}

fn walk(root: &std::path::Path, dir: &str, files: &mut Vec<String>) {
    let entries =
        std::fs::read_dir(root.join(dir)).unwrap_or_else(|e| panic!("cannot read {dir}: {e}"));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("cannot read {dir}: {e}"));
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{dir}/{name}");
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            walk(root, &path, files);
        } else {
            files.push(path);
        }
    }
}

fn pascal(key: &str) -> String {
    key.split('-')
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
        })
        .collect()
}

fn sgr(ansi: Option<u64>, bold: bool) -> String {
    let color = match ansi {
        None => (!bold).then(|| "39".to_owned()),
        Some(n @ 0..=7) => Some((30 + n).to_string()),
        Some(n @ 8..=15) => Some((90 + n - 8).to_string()),
        Some(n) => Some(format!("38;5;{n}")),
    };
    match (bold, color) {
        (true, Some(c)) => format!("1;{c}"),
        (true, None) => "1".to_owned(),
        (false, Some(c)) => c,
        (false, None) => unreachable!("a default, non-bold role has SGR 39"),
    }
}

fn roles(out: &mut String, roles: &Value) {
    let roles = roles.as_object().expect("`roles` is an object");
    let mut variants = String::new();
    let mut names = String::new();
    let mut ansi = String::new();
    let mut default = String::new();
    let mut bold = String::new();
    let mut sgrs = String::new();
    let mut all = String::new();
    for (key, role) in roles {
        let variant = pascal(key);
        let index = role["ansi"].as_u64();
        let is_bold = role["bold"]
            .as_bool()
            .unwrap_or_else(|| panic!("role {key}: `bold` must be a bool"));
        if let Some(n) = index {
            assert!(n <= 21, "role {key}: ansi {n} is not in 0..=21");
            assert!(
                !key.starts_with("banner-") || n <= 15,
                "role {key}: the banner prints to the host terminal and may use indices 0..=15 only"
            );
        } else {
            assert!(
                role["ansi"].is_null(),
                "role {key}: `ansi` must be a number or null"
            );
        }
        let _ = writeln!(variants, "    {variant},");
        let _ = writeln!(names, "            Role::{variant} => {key:?},");
        // A role with no index uses the terminal's default foreground. That is
        // ANSI 7 (base05) in both palettes, so `ansi()` reports 7 for it.
        let _ = writeln!(
            ansi,
            "            Role::{variant} => {},",
            index.unwrap_or(7)
        );
        let _ = writeln!(
            default,
            "            Role::{variant} => {},",
            index.is_none()
        );
        let _ = writeln!(bold, "            Role::{variant} => {is_bold},");
        let _ = writeln!(
            sgrs,
            "            Role::{variant} => {:?},",
            sgr(index, is_bold)
        );
        let _ = writeln!(all, "        Role::{variant},");
    }
    let n = roles.len();
    let _ = write!(
        out,
        "/// A color role from `docs/repo/design.md`. Code names a role, never a raw\n\
         /// ANSI index or a hex value.\n\
         #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\n\
         pub enum Role {{\n{variants}}}\n\n\
         impl Role {{\n\
         \x20   /// Every role, in the order of the JSON file.\n\
         \x20   pub const ALL: [Role; {n}] = [\n{all}    ];\n\n\
         \x20   /// The role's key in `tokyo-night.json`.\n\
         \x20   pub const fn name(self) -> &'static str {{\n        match self {{\n{names}        }}\n    }}\n\n\
         \x20   /// The ANSI palette index (0 to 21). A role that uses the terminal's\n\
         \x20   /// default foreground ([`Role::is_default`]) reports 7, which is the same\n\
         \x20   /// slot (base05) as the default foreground.\n\
         \x20   pub const fn ansi(self) -> u8 {{\n        match self {{\n{ansi}        }}\n    }}\n\n\
         \x20   /// True when the role uses the terminal's default foreground (SGR 39).\n\
         \x20   pub const fn is_default(self) -> bool {{\n        match self {{\n{default}        }}\n    }}\n\n\
         \x20   /// True when the role is bold.\n\
         \x20   pub const fn bold(self) -> bool {{\n        match self {{\n{bold}        }}\n    }}\n\n\
         \x20   /// The SGR parameters, for example `1;34`. Write `ESC [ <sgr> m`.\n\
         \x20   pub const fn sgr(self) -> &'static str {{\n        match self {{\n{sgrs}        }}\n    }}\n}}\n\n"
    );
}

fn hex(v: &Value) -> &str {
    let s = v.as_str().expect("a color is a string");
    assert!(s.len() == 7 && s.starts_with('#'), "bad hex color {s:?}");
    s
}

fn themes(out: &mut String, themes: &Value) {
    out.push_str(
        "/// One theme: the base16/24 slots, the semantic tokens and ANSI 0 to 21.\n\
         #[derive(Clone, Copy, Debug)]\n\
         pub struct Palette {\n\
         \x20   /// The theme key, for example `tokyo-night-dark`.\n    pub id: &'static str,\n\
         \x20   /// `dark` or `light`.\n    pub variant: &'static str,\n\
         \x20   /// `(slot, hex)` for `base00` to `base17`.\n    pub base: &'static [(&'static str, &'static str)],\n\
         \x20   /// `(token, hex)` for the semantic tokens, such as `fg` and `accent`.\n    pub tokens: &'static [(&'static str, &'static str)],\n\
         \x20   /// Hex for ANSI indices 0 to 21.\n    pub ansi: [&'static str; 22],\n}\n\n",
    );
    let mut consts = Vec::new();
    for (id, theme) in themes.as_object().expect("`themes` is an object") {
        let name = id.replace('-', "_").to_uppercase();
        let palette = theme["palette"].as_object().expect("palette is an object");
        let refs = theme["ansiRefs"].as_array().expect("ansiRefs is an array");
        assert_eq!(refs.len(), 22, "{id}: ansiRefs must have 22 entries");
        let mut base = String::new();
        for (slot, color) in palette {
            let _ = writeln!(base, "        ({slot:?}, {:?}),", hex(color));
        }
        let mut tokens = String::new();
        for (token, color) in theme["tokens"].as_object().expect("tokens is an object") {
            let _ = writeln!(tokens, "        ({token:?}, {:?}),", hex(color));
        }
        let mut ansi = String::new();
        for slot in refs {
            let slot = slot.as_str().expect("ansiRefs holds strings");
            let color = palette
                .get(slot)
                .unwrap_or_else(|| panic!("{id}: no slot {slot}"));
            let _ = writeln!(ansi, "        {:?},", hex(color));
        }
        let variant = theme["variant"].as_str().expect("variant is a string");
        let _ = write!(
            out,
            "pub const {name}: Palette = Palette {{\n    id: {id:?},\n    variant: {variant:?},\n    base: &[\n{base}    ],\n    tokens: &[\n{tokens}    ],\n    ansi: [\n{ansi}    ],\n}};\n\n"
        );
        consts.push(name);
    }
    let _ = writeln!(
        out,
        "/// Every theme.\npub const THEMES: [Palette; {}] = [{}];",
        consts.len(),
        consts.join(", ")
    );
}
