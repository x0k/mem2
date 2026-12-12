//! Config file handling: loading the unresolved YAML config, redacting
//! literal secrets for the form view, restoring them on save, and
//! persisting the file atomically. Resolved secret values never
//! round-trip to JavaScript — the form view masks them and a blank
//! means "keep what's in the file" (see the crate-level docs in lib.rs).

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use mem2_collect::config::Config;
use serde_json::{Map, Value};

use crate::{AppInner, CmdResult, GuiError};

/// Load the on-disk config, or an empty default when no config file
/// exists yet. A missing file is deliberately NOT created here: on
/// first launch the GUI must be able to tell "never set up" (see
/// `app_info`'s `config_exists`) and show its connection-setup dialog;
/// the file appears only when the user saves settings (`save_config` /
/// `save_config_text` create it).
pub(crate) fn load_or_default_config(path: &Path) -> anyhow::Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    Config::parse_unresolved(&text)
}

/// Every command that actually talks to sources/the server requires a
/// saved config first (the GUI blocks its UI behind connection setup
/// until then; this keeps the tray menu from bypassing the dialog).
pub(crate) fn require_config_file(inner: &AppInner) -> CmdResult<()> {
    if inner.config_path.exists() {
        Ok(())
    } else {
        Err("no collector config yet: finish connection setup first".into())
    }
}

/// Serialize the unresolved config for the form view, redacting literal
/// secrets: a literal server token / IMAP password becomes null plus a
/// `__…LiteralSet` flag (so save can restore it from the file), and
/// `pdf_passwords` values become "" (blank = keep on save).
pub(crate) fn redacted_config_value(config: &Config) -> CmdResult<Value> {
    let mut value = serde_json::to_value(config)
        .map_err(|e| GuiError::msg(format!("serialize config for form: {e}")))?;
    if let Some(server) = value.get_mut("server").and_then(Value::as_object_mut) {
        redact_literal(server, "token", "__tokenLiteralSet");
        server.insert(
            "__keyringTokenSet".to_string(),
            Value::Bool(mem2_collect::config::keyring_has_token()),
        );
    }
    if let Some(sources) = value.get_mut("sources").and_then(Value::as_array_mut) {
        for source in sources.iter_mut().filter_map(Value::as_object_mut) {
            redact_literal(source, "password", "__passwordLiteralSet");
            if let Some(passwords) = source
                .get_mut("pdf_passwords")
                .and_then(Value::as_object_mut)
            {
                for entry in passwords.values_mut() {
                    *entry = Value::String(String::new());
                }
            }
        }
    }
    Ok(value)
}

fn redact_literal(obj: &mut Map<String, Value>, key: &str, flag: &str) {
    // Only a whole-string `${VAR}` is an env reference (kept, it carries
    // no secret); anything else containing `${` is a literal secret and
    // must be redacted like any other.
    let is_env_ref = |v: &str| {
        let v = v.trim();
        v.starts_with("${")
            && v.ends_with('}')
            && !v[2..v.len().saturating_sub(1)].contains(['{', '}'])
    };
    let is_literal = obj
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|v| !is_env_ref(v));
    if is_literal {
        obj.insert(key.to_string(), Value::Null);
        obj.insert(flag.to_string(), Value::Bool(true));
    }
}

fn strip_dunder_flags(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| !k.starts_with("__"));
            for child in map.values_mut() {
                strip_dunder_flags(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_dunder_flags(item);
            }
        }
        _ => {}
    }
}

/// Reattach secrets that the form view redacted: per-source passwords
/// flagged `__passwordLiteralSet` (captured by index by the caller —
/// the server token flag is handled there too) and blanked
/// `pdf_passwords` entries are restored from the existing (unresolved)
/// file config, matched by name, then by index.
fn restore_redacted_secrets(incoming: &mut Config, existing: &Config, password_flags: &[bool]) {
    for (i, src) in incoming.sources.iter_mut().enumerate() {
        let prior = existing
            .sources
            .iter()
            .find(|p| p.name == src.name && src.name.is_some())
            .or_else(|| existing.sources.get(i));
        let Some(prior) = prior else { continue };
        let flagged = password_flags.get(i).copied().unwrap_or(false);
        if src.password.is_none()
            && (flagged || (src.password_env.is_some() && prior.password_env.is_none()))
        {
            src.password.clone_from(&prior.password);
        }
        for (glob, value) in src.pdf_passwords.iter_mut() {
            if value.is_empty()
                && let Some(old) = prior.pdf_passwords.get(glob)
            {
                *value = old.clone();
            }
        }
    }
}

/// Parse a form-submitted config value into a `Config` with redacted
/// secrets restored from the file on disk. Single implementation behind
/// both `save_config` (persist) and `loaded_from_draft` (test without
/// saving) so the two paths cannot drift.
///
/// The `__…LiteralSet` flags are captured before stripping. If a config
/// file exists but cannot be read or parsed, the error propagates:
/// proceeding would silently overwrite the disk secrets with the
/// redacted (null/blank) form values. Only a missing file (first run)
/// skips restoration.
pub(crate) fn config_from_form_value(value: Value, config_path: &Path) -> CmdResult<Config> {
    let mut value = value;
    let had_token_flag = value
        .get("server")
        .and_then(|s| s.get("__tokenLiteralSet"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let password_flags: Vec<bool> = value
        .get("sources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|s| {
                    s.get("__passwordLiteralSet")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    strip_dunder_flags(&mut value);
    let mut incoming: Config = serde_json::from_value(value)
        .map_err(|e| GuiError::validation(format!("invalid config from form: {e}")))?;
    if config_path.exists() {
        let text =
            std::fs::read_to_string(config_path).map_err(|e| GuiError::io(config_path, &e))?;
        let existing =
            Config::parse_unresolved(&text).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        if had_token_flag && incoming.server.token.is_none() {
            incoming.server.token = existing.server.token.clone();
        }
        restore_redacted_secrets(&mut incoming, &existing, &password_flags);
    }
    Ok(incoming)
}

pub(crate) fn config_base_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Write the config file atomically (sibling temp file, fsync, rename)
/// with owner-only permissions on Unix — the file can hold literal
/// secrets, and a crash mid-write must not truncate it.
pub(crate) fn persist_config_text(config_path: &Path, text: &str) -> CmdResult<()> {
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| GuiError::io(parent, &e))?;
    }
    let tmp_path = config_path.with_extension("yaml.tmp");
    let write_result = (|| {
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp_path, text)?;
        }
        std::fs::rename(&tmp_path, config_path)?;
        Ok::<(), std::io::Error>(())
    })();
    write_result.map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        GuiError::io(config_path, &e)
    })
}

/// Resolve a form draft into a fully loaded config for checking, without
/// writing it to disk: `config_from_form_value` restores redacted
/// secrets, then the draft is resolved in memory (env refs expanded,
/// validated). This lets test buttons check the values on screen —
/// including before a config file exists at all (first-run wizard) —
/// without persisting edits.
pub(crate) fn loaded_from_draft(
    value: Value,
    config_path: &Path,
) -> CmdResult<mem2_collect::config::Loaded> {
    let incoming = config_from_form_value(value, config_path)?;
    // Resolve in memory — no saveable-YAML round-trip, which would
    // strip the literal secrets just restored above.
    incoming
        .resolve(&config_base_dir(config_path))
        .map_err(|e| GuiError::msg(format!("{e:#}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_config_path(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("mem2-gui-test-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("collector.yaml")
    }

    fn write_existing(path: &Path, yaml: &str) {
        std::fs::write(path, yaml).unwrap();
    }

    fn redacted_form(yaml: &str) -> Value {
        let config = Config::parse_unresolved(yaml).unwrap();
        redacted_config_value(&config).unwrap()
    }

    const TOKEN_YAML: &str =
        "server:\n  url: http://127.0.0.1:8799\n  token: secret-token\nsources: []\n";

    #[test]
    fn literal_token_survives_form_round_trip() {
        let path = temp_config_path("token");
        write_existing(&path, TOKEN_YAML);
        let form = redacted_form(TOKEN_YAML);
        assert_eq!(form["server"]["token"], Value::Null);
        assert_eq!(form["server"]["__tokenLiteralSet"], Value::Bool(true));
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(restored.server.token.as_deref(), Some("secret-token"));
    }

    #[test]
    fn unreadable_existing_config_errors_instead_of_dropping_secrets() {
        let path = temp_config_path("garbage");
        write_existing(&path, "::: not yaml: [\n");
        let form = redacted_config_value(&Config::default()).unwrap();
        assert!(config_from_form_value(form, &path).is_err());
    }

    #[test]
    fn missing_existing_config_skips_restore() {
        let path = temp_config_path("missing");
        let form = redacted_config_value(&Config::default()).unwrap();
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(restored.server.token, None);
    }

    #[test]
    fn imap_literal_password_restored_via_flag() {
        let yaml = "server:\n  url: http://127.0.0.1:8799\n  token: secret-token\nsources:\n  - name: mail\n    type: imap\n    host: imap.example.com\n    username: me@example.com\n    password: literal-pw\n";
        let path = temp_config_path("imap");
        write_existing(&path, yaml);
        let form = redacted_form(yaml);
        assert_eq!(form["sources"][0]["password"], Value::Null);
        assert_eq!(
            form["sources"][0]["__passwordLiteralSet"],
            Value::Bool(true)
        );
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(restored.sources[0].password.as_deref(), Some("literal-pw"));
    }

    #[test]
    fn pdf_passwords_blank_restored() {
        let yaml = "server:\n  url: http://127.0.0.1:8799\n  token: secret-token\nsources:\n  - name: inbox\n    type: folder\n    path: ~/Documents\n    pdf_passwords:\n      \"*.pdf\": pdfpw\n";
        let path = temp_config_path("pdfpw");
        write_existing(&path, yaml);
        let form = redacted_form(yaml);
        assert_eq!(
            form["sources"][0]["pdf_passwords"]["*.pdf"],
            Value::String(String::new())
        );
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(
            restored.sources[0]
                .pdf_passwords
                .get("*.pdf")
                .map(String::as_str),
            Some("pdfpw")
        );
    }

    #[test]
    fn redact_keeps_full_env_ref_but_redacts_embedded_dollar_brace() {
        let mut config = Config::default();
        config.server.token = Some("${MY_TOKEN}".to_string());
        let value = redacted_config_value(&config).unwrap();
        assert_eq!(
            value["server"]["token"],
            Value::String("${MY_TOKEN}".to_string())
        );
        assert!(value["server"].get("__tokenLiteralSet").is_none());

        config.server.token = Some("abc${DEF".to_string());
        let value = redacted_config_value(&config).unwrap();
        assert_eq!(value["server"]["token"], Value::Null);
        assert_eq!(value["server"]["__tokenLiteralSet"], Value::Bool(true));
    }

    #[test]
    fn loaded_from_draft_resolves_restored_token_and_new_url() {
        let path = temp_config_path("draft");
        write_existing(&path, TOKEN_YAML);
        let mut form = redacted_form(TOKEN_YAML);
        form["server"].as_object_mut().unwrap().insert(
            "url".to_string(),
            Value::String("http://127.0.0.1:9999".to_string()),
        );
        let loaded = loaded_from_draft(form, &path).unwrap();
        assert_eq!(loaded.token, "secret-token");
        assert_eq!(loaded.server_url, "http://127.0.0.1:9999");
    }
}
