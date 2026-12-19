# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.3.0] — read/write fork (rbaray6969/eero-mcp)

Fork of upstream v0.2.2. Adds an opt-in write surface; the default server stays read-only.

### 🚀 Features

* **writes:** 12 gated write tools (`reboot_eero`, `reboot_network`, `set_eero_led`,
  `set_eero_led_brightness`, `set_eero_location`, `set_sqm`, `set_guest_network`,
  `set_guest_password`, `block_device`, `unblock_device`, `pin_default_channel`,
  `run_speed_test`), registered only with `EERO_MCP_ALLOW_WRITES=1`. Every write requires
  `confirm: true`, is sent exactly once, is never retried and is audit-logged on stderr.
* **radio:** new read `get_radio_settings` (channel and power per eero radio), registered in
  both modes; routed through rusteero's public transport with a fork-owned route constant.
* **writes:** `pin_default_channel` exposes the app's `node_setup` "use the default wifi
  channel" tool (form `default_channel_duration`, 60–7200 s) — a temporary default-channel
  pin, not arbitrary channel selection.
* **server:** mode-aware title and instructions (`INSTRUCTIONS_WRITES`), a dedicated write
  call path (`write_in` / `write_in_for`) with no retry and no credential re-read, and a
  `write tools:` line in `eero-mcp status`.
* **config:** `EERO_MCP_ALLOW_WRITES` (only `1` enables; any other set value fails startup).

### 🔒 Safety

* `tests/read_only_guard.rs` (upstream's absolute read-only source guard) is replaced by
  `tests/write_surface_guard.rs`: writes are pinned to `src/tools/writes.rs`, the raw
  transport to three files, dangerous unexposed writes banned everywhere.
* New suites: `tests/tools_writes.rs` (gate, confirm, exact wire shape of every write,
  never-retry on 500/401, SQM read-compare-skip), `tests/tools_radio.rs`; `tests/schema.rs`
  extended with the 54-tool writes-mode catalogue, annotations and confirm-schema checks.

### 📦 Dependencies

* `reqwest` added (default-features off, Method only) for the two fork route constants;
  unified with rusteero's own reqwest.

## [0.2.2](https://github.com/fulviofreitas/eero-mcp/compare/v0.2.1...v0.2.2) (2026-11-24)

### 🐛 Bug Fixes

* **deps:** ship url 2.5.9 (RUSTSEC-2026-0592) and rusteero 3.0.3 ([#18](https://github.com/fulviofreitas/eero-mcp/issues/18)) ([3589631](https://github.com/fulviofreitas/eero-mcp/commit/3589631126191b3c56443573e0d660b035dd9825))

## [0.2.1](https://github.com/fulviofreitas/eero-mcp/compare/v0.2.0...v0.2.1) (2026-11-22)

### 🐛 Bug Fixes

* **deps:** clear the cargo-deny advisories blocking CI ([#13](https://github.com/fulviofreitas/eero-mcp/issues/13)) ([690f4d2](https://github.com/fulviofreitas/eero-mcp/commit/690f4d2326f5885fe8eb1cf4ba3fd8e9699c1c7d))
