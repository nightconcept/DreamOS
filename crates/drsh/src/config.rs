//! `/config/shell.toml`: the greeting and the prompt segments.

/// The shell settings. Every setting is on by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShellConfig {
    /// Print the greeting at session start.
    pub greeting: bool,
    pub prompt: Segments,
}

/// Which segments the prompt's info line shows (`[prompt]` in the file).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Segments {
    pub folder: bool,
    pub apps: bool,
    pub took: bool,
    pub clock: bool,
}

impl Default for ShellConfig {
    fn default() -> Self {
        ShellConfig {
            greeting: true,
            prompt: Segments {
                folder: true,
                apps: true,
                took: true,
                clock: true,
            },
        }
    }
}

fn flag(table: &toml::Table, key: &str, name: &str, into: &mut bool) -> Result<(), String> {
    match table.get(key) {
        None => Ok(()),
        Some(toml::Value::Boolean(b)) => {
            *into = *b;
            Ok(())
        }
        Some(other) => Err(format!(
            "`{name}` must be true or false, not {}",
            other.type_str()
        )),
    }
}

fn unknown(table: &toml::Table, known: &[&str], prefix: &str) -> Result<(), String> {
    match table.keys().find(|k| !known.contains(&k.as_str())) {
        Some(key) => Err(format!("unknown setting `{prefix}{key}`")),
        None => Ok(()),
    }
}

impl ShellConfig {
    /// Parse the file. An error is one line.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn parse(text: &str) -> Result<ShellConfig, String> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| {
            let line = e
                .span()
                .map(|span| format!("line {}: ", text[..span.start].matches('\n').count() + 1))
                .unwrap_or_default();
            let message = e.message().split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{line}{message}")
        })?;
        unknown(&table, &["greeting", "prompt"], "")?;
        let mut config = ShellConfig::default();
        flag(&table, "greeting", "greeting", &mut config.greeting)?;
        match table.get("prompt") {
            None => {}
            Some(toml::Value::Table(prompt)) => {
                const SEGMENTS: [&str; 4] = ["folder", "apps", "took", "clock"];
                unknown(prompt, &SEGMENTS, "prompt.")?;
                let s = &mut config.prompt;
                flag(prompt, "folder", "prompt.folder", &mut s.folder)?;
                flag(prompt, "apps", "prompt.apps", &mut s.apps)?;
                flag(prompt, "took", "prompt.took", &mut s.took)?;
                flag(prompt, "clock", "prompt.clock", &mut s.clock)?;
            }
            Some(other) => {
                return Err(format!(
                    "`prompt` must be a table, not {}",
                    other.type_str()
                ));
            }
        }
        Ok(config)
    }
}
