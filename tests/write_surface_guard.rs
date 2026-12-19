//! The write-surface guard (fork replacement for upstream's `read_only_guard.rs`).
//!
//! Upstream guarantees the server *cannot* write by banning every write name from `src/`. This
//! fork deliberately adds a gated write surface, so that absolute guarantee is replaced by a
//! pinned one: writes may exist, but only in one module, only through the gated call path, and
//! only the twelve catalogued tools. This guard scans every file under `src/` and fails when:
//!
//! - an exposed write method (the rusteero `Client` methods the write tools call, plus the SQM
//!   read they compare against) is named as a call or path outside `src/tools/writes.rs`;
//! - a dangerous write this fork does NOT expose (network name/password, DNS, firmware apply,
//!   port/node actions, nightlights, ...) is named as a call or path anywhere in `src/`, except
//!   the two upstream pins: `logout` in the login module and CLI, `set_session_token` in the
//!   server's credential re-read;
//! - the raw transport (`.transport()`) is reached outside the three pinned files: `src/ids.rs`
//!   (upstream's one host-read exception), `src/tools/radio.rs` and `src/tools/writes.rs` (the
//!   fork's two extra routes);
//! - `RequestBody` or the fork's route templates (`node_setup`, `radio_settings`) are named
//!   outside those same two tool modules (`ApiVersion` alone is also legal in `src/ids.rs`,
//!   upstream's nested-url validation);
//! - `with_writes` is named outside its definition (`src/server.rs`) and its one production
//!   call site (`src/main.rs`);
//! - the router merge in `src/tools/mod.rs` loses its `if writes_enabled` gate.
//!
//! Matching is identifier-boundary and call-shaped: a name counts when followed by `(` (a call
//! or definition) or preceded by `::` (a path). Prose in doc comments and the agent-facing
//! instructions may name the tools freely; only code-shaped mentions are pinned. The runtime
//! side of the guarantee (no write tool listed by default, `confirm` required, one request, no
//! retry) is pinned by `tests/tools_writes.rs` and `tests/schema.rs`.

use std::fs;
use std::path::{Path, PathBuf};

/// The rusteero methods the write tools call, plus the SQM read `set_sqm` compares against.
/// Legal only in `src/tools/writes.rs`.
const EXPOSED_WRITES: &[&str] = &[
    "reboot_eero",
    "reboot_network",
    "set_led",
    "set_led_brightness",
    "set_location",
    "get_sqm_settings",
    "set_sqm",
    "set_guest_network",
    "set_guest_password",
    "add_to_blacklist",
    "remove_from_blacklist",
    "run_speed_test",
];

/// Writes this fork deliberately does not expose: banned everywhere in `src/` (call-shaped).
const DANGEROUS_UNEXPOSED: &[&str] = &[
    "set_network_name",
    "set_network_password",
    "clear_network_password",
    "set_hide_5g",
    "set_dns",
    "set_dns_settings",
    "apply_update",
    "node_action",
    "port_action",
    "led_cycle",
    "nightlight_override",
    "set_nightlight",
    "set_nightlight_brightness",
    "set_nightlight_schedule",
    "clear_guest_password",
    "set_backup",
    "configure_sqm",
    "set_sqm_enabled",
    "set_sqm_bandwidth",
    "set_sqm_auto",
];

/// The two upstream pins that stay: the login module's sign-out and the server's one
/// in-memory session setter.
const PINNED_ELSEWHERE: &[(&str, &[&str])] = &[
    ("logout", &["src/auth.rs", "src/cli.rs"]),
    ("set_session_token", &["src/server.rs"]),
];

/// The only files that may reach the raw transport.
const TRANSPORT_FILES: &[&str] = &["src/ids.rs", "src/tools/radio.rs", "src/tools/writes.rs"];

/// The only files that may name `RequestBody` or the fork's route templates.
const ROUTE_FILES: &[&str] = &["src/tools/radio.rs", "src/tools/writes.rs"];

/// `with_writes`: the definition and the one production call site.
const WITH_WRITES_FILES: &[&str] = &["src/server.rs", "src/main.rs"];

const WRITES_FILE: &str = "src/tools/writes.rs";

/// Every `.rs` file under `src/`, as paths relative to the crate root with forward slashes.
fn source_files(root: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let relative = path
                    .strip_prefix(root)
                    .expect("under the root")
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = fs::read_to_string(&path).expect("readable source");
                out.push((relative, text));
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("src"), root, &mut out);
    out.sort();
    out
}

/// Whether `name` appears code-shaped in `text`: followed by `(` (call or definition) or
/// preceded by `::` (path), with an identifier boundary on the other side.
fn named_as_code(text: &str, name: &str) -> bool {
    let bytes = text.as_bytes();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut start = 0;
    while let Some(found) = text[start..].find(name) {
        let at = start + found;
        let before_ok = at == 0 || !is_ident(bytes[at - 1]);
        let after = at + name.len();
        let after_ok = after >= bytes.len() || !is_ident(bytes[after]);
        if before_ok && after_ok {
            let call = bytes.get(after) == Some(&b'(');
            let path = at >= 2 && &bytes[at - 2..at] == b"::";
            if call || path {
                return true;
            }
        }
        start = at + name.len();
    }
    false
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn exposed_writes_live_only_in_the_writes_module() {
    for (file, text) in source_files(&root()) {
        for name in EXPOSED_WRITES {
            if named_as_code(&text, name) {
                assert_eq!(
                    file, WRITES_FILE,
                    "{name} is named as code in {file}; writes belong only in {WRITES_FILE}"
                );
            }
        }
    }
}

#[test]
fn dangerous_unexposed_writes_are_named_nowhere() {
    for (file, text) in source_files(&root()) {
        for name in DANGEROUS_UNEXPOSED {
            assert!(
                !named_as_code(&text, name),
                "{name} is named as code in {file}; this fork does not expose it"
            );
        }
    }
}

#[test]
fn the_upstream_pins_stay_pinned() {
    for (file, text) in source_files(&root()) {
        for (name, allowed) in PINNED_ELSEWHERE {
            if named_as_code(&text, name) {
                assert!(
                    allowed.contains(&file.as_str()),
                    "{name} is named as code in {file}; allowed only in {allowed:?}"
                );
            }
        }
    }
}

#[test]
fn the_raw_transport_is_pinned_to_three_files() {
    for (file, text) in source_files(&root()) {
        if text.contains(".transport()") {
            assert!(
                TRANSPORT_FILES.contains(&file.as_str()),
                ".transport() in {file}; allowed only in {TRANSPORT_FILES:?}"
            );
        }
    }
}

#[test]
fn request_bodies_and_fork_routes_are_pinned_to_the_two_tool_modules() {
    for (file, text) in source_files(&root()) {
        for needle in ["RequestBody", "node_setup", "radio_settings"] {
            if text.contains(needle) {
                assert!(
                    ROUTE_FILES.contains(&file.as_str()),
                    "{needle} in {file}; allowed only in {ROUTE_FILES:?}"
                );
            }
        }
    }
}

#[test]
fn with_writes_has_one_definition_and_one_production_call_site() {
    for (file, text) in source_files(&root()) {
        if named_as_code(&text, "with_writes") {
            assert!(
                WITH_WRITES_FILES.contains(&file.as_str()),
                "with_writes in {file}; allowed only in {WITH_WRITES_FILES:?}"
            );
        }
    }
}

#[test]
fn the_router_merge_keeps_its_gate() {
    let text = fs::read_to_string(root().join("src/tools/mod.rs")).expect("tools/mod.rs");
    assert!(
        text.contains("if writes_enabled"),
        "the writes router must stay behind the writes_enabled gate"
    );
    assert!(
        text.contains("router(writes_enabled: bool)"),
        "the router takes the mode explicitly"
    );
}

#[test]
fn the_matcher_itself_is_strict() {
    // Calls and paths count; prose and longer identifiers do not.
    assert!(named_as_code("c.reboot_eero(eero, net)", "reboot_eero"));
    assert!(named_as_code("Client::reboot_eero", "reboot_eero"));
    assert!(named_as_code("pub fn with_writes(mut self)", "with_writes"));
    assert!(!named_as_code(
        "reboot_network restarts every node",
        "reboot_network"
    ));
    assert!(!named_as_code("reboot_eeros", "reboot_eero"));
    assert!(!named_as_code("xreboot_eero(", "reboot_eero"));
}
