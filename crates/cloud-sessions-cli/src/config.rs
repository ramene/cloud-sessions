//! `config.json` in the config folder: settings the person writes. It never holds a secret: the API key stays in
//! its own file, whose path is `api_key_file` (set only by `cloud-sessions auth set-api-key-file` at a terminal).
//!
//! Keys: `api_key_file` (path), `limit_ceiling_dollars` (default 50), `mcp_spending_tools` (default false: no MCP
//! tool can change a limit or send into an API session), `approve_command` (argv list; see `approve`),
//! `github_command` (argv prefix; default `github-delegate run --user <github_account> --`), `github_account`,
//! `agent_model` and `environment_id` (for `launch`).
use crate::Result;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const DEFAULT_CEILING_DOLLARS: u64 = 50;

pub fn path(home: &Path) -> PathBuf {
    home.join("config.json")
}
/// The config, or `{}` when there is none. A file that is not a JSON object is an error (nothing is guessed).
pub fn load(home: &Path) -> Result<Value> {
    match std::fs::read_to_string(path(home)) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| {
                format!(
                    "{} is not a JSON object; fix or remove it.",
                    path(home).display()
                )
            }),
        Err(_) => Ok(json!({})),
    }
}
/// Set (or with `Value::Null`, remove) one key.
pub fn set(home: &Path, key: &str, value: Value) -> Result<()> {
    let mut config = load(home)?;
    match value {
        Value::Null => {
            config.as_object_mut().map(|m| m.remove(key));
        }
        v => config[key] = v,
    }
    std::fs::create_dir_all(home)
        .map_err(|e| format!("Could not create the config folder: {e}"))?;
    std::fs::write(
        path(home),
        serde_json::to_string_pretty(&config).unwrap_or_default() + "\n",
    )
    .map_err(|e| format!("Could not save the config: {e}"))
}
pub fn api_key_file(home: &Path) -> Option<PathBuf> {
    load(home).ok()?["api_key_file"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}
/// The highest total limit `limit` and `launch` accept, in cents.
pub fn ceiling_cents(home: &Path) -> u64 {
    load(home)
        .ok()
        .and_then(|c| c["limit_ceiling_dollars"].as_f64())
        .filter(|d| d.is_finite() && *d > 0.0)
        .map_or(DEFAULT_CEILING_DOLLARS * 100, |d| {
            (d * 100.0).round() as u64
        })
}
pub fn mcp_spending_tools(home: &Path) -> bool {
    load(home).is_ok_and(|c| c["mcp_spending_tools"] == true)
}
/// An argv list from the config (`["prog","arg",…]`), None when absent.
pub fn argv(home: &Path, key: &str) -> Result<Option<Vec<String>>> {
    let config = load(home)?;
    match &config[key] {
        Value::Null => Ok(None),
        Value::Array(list)
            if !list.is_empty()
                && list
                    .iter()
                    .all(|v| v.as_str().is_some_and(|s| !s.is_empty())) =>
        {
            Ok(Some(
                list.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect(),
            ))
        }
        _ => Err(format!(
            "{key} in {} must be a list of words, like [\"program\", \"arg\"].",
            path(home).display()
        )),
    }
}
