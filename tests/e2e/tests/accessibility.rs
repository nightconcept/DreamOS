//! F1-07: the `screen_reader` setting in `config.toml` and how it reaches the page.

use std::fs;

use dream_e2e::{Dream, Error};

/// A launch whose `DREAM_HOME` already holds this `config.toml`.
fn launch_with_config(config: &str) -> Result<dream_e2e::Launch, Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("configured");
    fs::create_dir_all(&home)?;
    fs::write(home.join("config.toml"), config)?;
    Ok(launch.env("DREAM_HOME", home))
}

/// The `screen_reader` value the page gets from `/api/config`.
fn page_screen_reader(dream: &Dream) -> Result<bool, Error> {
    let page = dream.get("/api/config")?;
    assert_eq!(page.status, 200, "{}", page.body);
    let json: serde_json::Value = serde_json::from_str(&page.body)
        .unwrap_or_else(|e| panic!("/api/config is not JSON: {e}: {}", page.body));
    Ok(json["screen_reader"]
        .as_bool()
        .unwrap_or_else(|| panic!("/api/config has no screen_reader bool: {}", page.body)))
}

#[test]
fn screen_reader_is_off_by_default() -> Result<(), Error> {
    let dream = Dream::start()?;
    assert!(!page_screen_reader(&dream)?);
    Ok(())
}

#[test]
fn screen_reader_in_config_toml_reaches_the_page() -> Result<(), Error> {
    for value in [true, false] {
        let dream = launch_with_config(&format!("screen_reader = {value}\n"))?.start()?;
        assert_eq!(page_screen_reader(&dream)?, value);
    }
    Ok(())
}

#[test]
fn bad_screen_reader_in_config_toml_gives_a_one_line_error_that_names_the_file() {
    for (text, expect) in [
        (
            "screen_reader = \"yes\"\n",
            "`screen_reader` must be true or false, not string",
        ),
        (
            "screen_reader = 1\n",
            "`screen_reader` must be true or false, not integer",
        ),
    ] {
        let launch = launch_with_config(text).expect("launch");
        let err = match launch.start() {
            Ok(_) => panic!("dream started with config.toml {text:?}"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("config.toml"), "{text:?}: {err}");
        assert!(err.contains(expect), "{text:?}: {err}");
        assert!(!err.contains("panicked"), "{text:?}: {err}");
    }
}

#[test]
fn new_config_toml_shows_the_screen_reader_default() -> Result<(), Error> {
    let dream = Dream::start()?;
    let text = fs::read_to_string(dream.home().join("config.toml"))?;
    assert!(
        text.contains("# screen_reader = false"),
        "config.toml:\n{text}"
    );
    Ok(())
}
