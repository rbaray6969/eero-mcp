//! The writes group (fork addition): tools 43 to 54, registered only when the server was built
//! with `EERO_MCP_ALLOW_WRITES=1` (the server's `with_writes` builder). A default server does not
//! list them at all, and the write call path refuses everything with `writes_disabled`.
//!
//! | # | Tool | rusteero write | Destructive |
//! |---|---|---|---|
//! | 43 | `reboot_eero` | `reboot_eero` | yes: the node's clients drop |
//! | 44 | `reboot_network` | `reboot_network` | yes: the whole mesh is offline for minutes |
//! | 45 | `set_eero_led` | `set_led` | no |
//! | 46 | `set_eero_led_brightness` | `set_led_brightness` | no |
//! | 47 | `set_eero_location` | `set_location` | no |
//! | 48 | `set_sqm` | `set_sqm` (read-compare-skip) | no |
//! | 49 | `set_guest_network` | `set_guest_network` | no |
//! | 50 | `set_guest_password` | `set_guest_password` | yes: guest clients reconnect |
//! | 51 | `block_device` | `add_to_blacklist` | yes: the device loses connectivity |
//! | 52 | `unblock_device` | `remove_from_blacklist` | no |
//! | 53 | `pin_default_channel` | `POST networks/{id}/node_setup` (fork route) | yes: clients briefly reconnect |
//! | 54 | `run_speed_test` | `run_speed_test` | no |
//!
//! # The safety model
//!
//! - Every tool requires `confirm: true`. Without it the call fails with
//!   `confirmation_required` before any request; the schema tells the agent to ask the user
//!   first. The server instructions repeat it.
//! - Every write goes through [`EeroMcp::write_in`] / [`EeroMcp::write_in_for`]: one request,
//!   never retried, never credential-re-read, one audit log line per attempt and outcome.
//! - Validation (ids, ranges, lengths) happens before the network is resolved and before any
//!   request, exactly like the read tools.
//! - `set_sqm` reads the current state first and skips the write when it already matches.
//! - `pin_default_channel` is the eero app's own "Use the default wifi channel" setup tool
//!   (`POST networks/{id}/node_setup`, form `default_channel_duration` in seconds, 60 to 7200,
//!   documented by the unofficial eero Desktop API reference). It moves the whole mesh to its
//!   default channel temporarily so a new node can join; it is not arbitrary channel selection,
//!   and eero returns to automatic selection afterwards. Unverified against a live network:
//!   eero may refuse it depending on firmware and account.
//!
//! No tool here sets an arbitrary Wi-Fi channel: eero's cloud API has no such write.

use reqwest::Method;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{Json, tool, tool_router};
use rusteero::routes::{ApiVersion, Resource};
use rusteero::transport::RequestBody;
use schemars::{JsonSchema, Schema};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::errors::ToolError;
use crate::ids;
use crate::output::ToolOutput;
use crate::params::{IdInput, drop_default};
use crate::server::EeroMcp;

/// A schemars field transform for an integer from 0 to 100 (`brightness`): single `integer`
/// type with `minimum` and `maximum`, no `default`, no `format` — the same portability rule
/// [`crate::params::range_1_100`] applies to the read tools' ranges.
fn range_0_100(schema: &mut Schema) {
    integer_range(schema, 0, 100);
}

/// A schemars field transform for an integer from 1 to 120 (`minutes`).
fn range_1_120(schema: &mut Schema) {
    integer_range(schema, 1, 120);
}

fn integer_range(schema: &mut Schema, minimum: i64, maximum: i64) {
    schema.remove("default");
    schema.remove("format");
    schema.insert("type".to_owned(), "integer".into());
    schema.insert("minimum".to_owned(), minimum.into());
    schema.insert("maximum".to_owned(), maximum.into());
}

/// `POST /2.2/networks/{id}/node_setup` — the app's "Use the default wifi channel" setup tool.
/// Form-encoded `default_channel_duration` in seconds (60 to 7200). Never published as a named
/// link, so no link preference.
static NODE_SETUP: Resource = Resource {
    method: Method::POST,
    version: ApiVersion::V2_2,
    template: "networks/{id}/node_setup",
    link: None,
};

/// The shared authorization gate: a write proceeds only with an explicit `confirm: true`.
fn confirmed(confirm: bool) -> Result<(), ToolError> {
    if confirm {
        Ok(())
    } else {
        Err(ToolError::confirmation_required())
    }
}

/// Input of `reboot_network` and `run_speed_test`.
// The field docs are published as schema descriptions for agents: no markdown backticks there.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetworkWriteParams {
    /// Network to change. Accepts a bare network id, an API path such as /2.2/networks/ID, or
    /// an absolute URL on the eero API origin, as a string or an integer. Omit it to use the
    /// account's only network; with several networks the call fails and lists their ids (call
    /// list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `reboot_eero`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RebootEeroParams {
    /// Eero node to change (required). Accepts a bare eero id, an API path such as
    /// /2.2/eeros/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// list_eeros shows each node's url; its last segment is the id.
    pub eero_id: IdInput,
    /// Network the node belongs to. Accepts a bare network id, an API path such as
    /// /2.2/networks/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// Omit it to use the account's only network; with several networks the call fails and
    /// lists their ids (call list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `set_eero_led`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLedParams {
    /// Eero node to change (required). Accepts a bare eero id, an API path such as
    /// /2.2/eeros/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// list_eeros shows each node's url; its last segment is the id.
    pub eero_id: IdInput,
    /// true turns the node's status LED on, false turns it off.
    pub enabled: bool,
    /// Network the node belongs to. Accepts a bare network id, an API path such as
    /// /2.2/networks/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// Omit it to use the account's only network; with several networks the call fails and
    /// lists their ids (call list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `set_eero_led_brightness`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLedBrightnessParams {
    /// Eero node to change (required). Accepts a bare eero id, an API path such as
    /// /2.2/eeros/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// list_eeros shows each node's url; its last segment is the id.
    pub eero_id: IdInput,
    /// LED brightness percentage, 0 to 100. Out-of-range values are rejected before any request.
    #[schemars(with = "i32", transform = range_0_100)]
    pub brightness: i32,
    /// Network the node belongs to. Accepts a bare network id, an API path such as
    /// /2.2/networks/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// Omit it to use the account's only network; with several networks the call fails and
    /// lists their ids (call list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `set_eero_location`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLocationParams {
    /// Eero node to change (required). Accepts a bare eero id, an API path such as
    /// /2.2/eeros/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// list_eeros shows each node's url; its last segment is the id.
    pub eero_id: IdInput,
    /// New location label for the node (the name shown in the app), 1 to 100 characters after
    /// trimming. This renames the node only; it changes nothing else.
    pub location: String,
    /// Network the node belongs to. Accepts a bare network id, an API path such as
    /// /2.2/networks/ID, or an absolute URL on the eero API origin, as a string or an integer.
    /// Omit it to use the account's only network; with several networks the call fails and
    /// lists their ids (call list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `set_sqm`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSqmParams {
    /// true enables Smart Queue Management (sqm, the app's "Optimize for Conferencing and
    /// Gaming"), false disables it. When the network already has this value the write is
    /// skipped and the result says so.
    pub enabled: bool,
    /// Network to change. Accepts a bare network id, an API path such as /2.2/networks/ID, or
    /// an absolute URL on the eero API origin, as a string or an integer. Omit it to use the
    /// account's only network; with several networks the call fails and lists their ids (call
    /// list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `set_guest_network`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetGuestNetworkParams {
    /// true turns the guest network on, false turns it off.
    pub enabled: bool,
    /// Optional new guest network name, 1 to 32 bytes after trimming. Omit it to keep the
    /// current name.
    #[serde(default)]
    #[schemars(with = "String", transform = drop_default)]
    pub name: Option<String>,
    /// Network to change. Accepts a bare network id, an API path such as /2.2/networks/ID, or
    /// an absolute URL on the eero API origin, as a string or an integer. Omit it to use the
    /// account's only network; with several networks the call fails and lists their ids (call
    /// list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `set_guest_password`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetGuestPasswordParams {
    /// New guest Wi-Fi password: 8 to 63 printable ASCII characters. Guest clients must
    /// reconnect with the new password. The value is never logged and redacted from results.
    pub password: String,
    /// Network to change. Accepts a bare network id, an API path such as /2.2/networks/ID, or
    /// an absolute URL on the eero API origin, as a string or an integer. Omit it to use the
    /// account's only network; with several networks the call fails and lists their ids (call
    /// list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `block_device` and `unblock_device`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceMacParams {
    /// The device's MAC address as list_devices shows it (required), for example
    /// aa:bb:cc:00:00:01.
    pub device_mac: IdInput,
    /// Network to change. Accepts a bare network id, an API path such as /2.2/networks/ID, or
    /// an absolute URL on the eero API origin, as a string or an integer. Omit it to use the
    /// account's only network; with several networks the call fails and lists their ids (call
    /// list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Input of `pin_default_channel`.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinDefaultChannelParams {
    /// How long the mesh stays on its default channel, in minutes: 1 to 120. This is the app's
    /// "Use the default wifi channel" setup tool, meant to let a new node join; clients may
    /// briefly reconnect. It does not select an arbitrary channel, and automatic channel
    /// selection resumes afterwards.
    #[schemars(with = "i32", transform = range_1_120)]
    pub minutes: i32,
    /// Network to change. Accepts a bare network id, an API path such as /2.2/networks/ID, or
    /// an absolute URL on the eero API origin, as a string or an integer. Omit it to use the
    /// account's only network; with several networks the call fails and lists their ids (call
    /// list_networks).
    #[serde(default)]
    #[schemars(with = "IdInput", transform = drop_default)]
    pub network_id: Option<IdInput>,
    /// Explicit authorization for this write (required). Must be true, and only after the user
    /// agreed to this exact change. false fails with confirmation_required and nothing is sent.
    /// The write is sent exactly once and is never retried.
    pub confirm: bool,
}

/// Validates a guest password: 8 to 63 printable ASCII characters (eero's Wi-Fi password rule).
fn guest_password_ok(password: &str) -> bool {
    (8..=63).contains(&password.len()) && password.bytes().all(|byte| (32..=126).contains(&byte))
}

#[tool_router(router = writes_router, vis = "pub(crate)")]
impl EeroMcp {
    #[tool(
        title = "Reboot one eero",
        description = concat!(
            "Restart one eero node. The node goes offline for a few minutes; its wireless ",
            "clients disconnect or move to another node until it returns. Requires confirm=true ",
            "after the user agreed; without it nothing is sent. Sent exactly once: never retry ",
            "or loop this tool. eero_id is required (list_eeros shows each node's url). ",
            "network_id defaults to the account's only network. A reboot also restarts the ",
            "node's automatic channel selection. Secret values are redacted."
        ),
        annotations(
            title = "Reboot one eero",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn reboot_eero(
        &self,
        Parameters(p): Parameters<RebootEeroParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let ids = self.ids();
        let choice = ids.network(p.network_id.as_ref())?;
        let eero = ids.eero(&p.eero_id)?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in_for("reboot_eero", "eero_id", &network, &eero, |c, net, eero| {
                Box::pin(c.reboot_eero(eero, Some(net)))
            })
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Reboot the whole network",
        description = concat!(
            "Restart every eero node on the network. The whole network loses Wi-Fi and internet ",
            "for several minutes. Use it only when the user explicitly asked for a full mesh ",
            "reboot, for example to re-run automatic channel selection. Requires confirm=true ",
            "after the user agreed; without it nothing is sent. Sent exactly once: never retry ",
            "or loop this tool; a 200 means accepted, not settled. network_id defaults to the ",
            "account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Reboot the whole network",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn reboot_network(
        &self,
        Parameters(p): Parameters<NetworkWriteParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in("reboot_network", &network, &(), |c, net, ()| {
                Box::pin(c.reboot_network(Some(net), None))
            })
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Set eero status LED",
        description = concat!(
            "Turn one eero node's status LED on or off. Requires confirm=true after the user ",
            "agreed; without it nothing is sent. Sent exactly once: never retry or loop this ",
            "tool. eero_id is required (list_eeros shows each node's url). network_id defaults ",
            "to the account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Set eero status LED",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn set_eero_led(
        &self,
        Parameters(p): Parameters<SetLedParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let ids = self.ids();
        let choice = ids.network(p.network_id.as_ref())?;
        let eero = ids.eero(&p.eero_id)?;
        let network = self.resolve_network(choice).await?;
        let args = (eero, p.enabled);
        let envelope = self
            .write_in_for(
                "set_eero_led",
                "eero_id",
                &network,
                &args,
                |c, net, (eero, enabled)| Box::pin(c.set_led(eero, *enabled, Some(net))),
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Set eero LED brightness",
        description = concat!(
            "Set one eero node's status LED brightness, 0 to 100 percent. Out-of-range values ",
            "are rejected before any request. Requires confirm=true after the user agreed; ",
            "without it nothing is sent. Sent exactly once: never retry or loop this tool. ",
            "eero_id is required (list_eeros shows each node's url). network_id defaults to the ",
            "account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Set eero LED brightness",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn set_eero_led_brightness(
        &self,
        Parameters(p): Parameters<SetLedBrightnessParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        if !(0..=100).contains(&p.brightness) {
            return Err(ToolError::invalid_argument(
                "brightness",
                "must be between 0 and 100",
            ));
        }
        let ids = self.ids();
        let choice = ids.network(p.network_id.as_ref())?;
        let eero = ids.eero(&p.eero_id)?;
        let network = self.resolve_network(choice).await?;
        let args = (eero, p.brightness);
        let envelope = self
            .write_in_for(
                "set_eero_led_brightness",
                "eero_id",
                &network,
                &args,
                |c, net, (eero, brightness)| {
                    Box::pin(c.set_led_brightness(eero, *brightness, Some(net)))
                },
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Set eero location label",
        description = concat!(
            "Rename one eero node's location label (the name shown in the app), 1 to 100 ",
            "characters. This changes the label only. Requires confirm=true after the user ",
            "agreed; without it nothing is sent. Sent exactly once: never retry or loop this ",
            "tool. eero_id is required (list_eeros shows each node's url). network_id defaults ",
            "to the account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Set eero location label",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn set_eero_location(
        &self,
        Parameters(p): Parameters<SetLocationParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let location = p.location.trim();
        if location.is_empty() || location.len() > 100 {
            return Err(ToolError::invalid_argument(
                "location",
                "must be 1 to 100 characters after trimming",
            ));
        }
        let ids = self.ids();
        let choice = ids.network(p.network_id.as_ref())?;
        let eero = ids.eero(&p.eero_id)?;
        let network = self.resolve_network(choice).await?;
        let args = (eero, location.to_owned());
        let envelope = self
            .write_in_for(
                "set_eero_location",
                "eero_id",
                &network,
                &args,
                |c, net, (eero, location)| Box::pin(c.set_location(eero, location, Some(net))),
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Set Smart Queue Management",
        description = concat!(
            "Enable or disable Smart Queue Management (sqm, the app's 'Optimize for Conferencing ",
            "and Gaming'). Reads the current state first and skips the write when it already ",
            "matches (the result says skipped). Requires confirm=true after the user agreed; ",
            "without it nothing is sent. Sent exactly once: never retry or loop this tool. ",
            "network_id defaults to the account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Set Smart Queue Management",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn set_sqm(
        &self,
        Parameters(p): Parameters<SetSqmParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        // Read-compare-skip: never write a settings-class value that already matches.
        let current = self
            .read_in(&network, &(), |c, net, ()| {
                Box::pin(c.get_sqm_settings(Some(net)))
            })
            .await?;
        let sqm = current.data().get("sqm");
        let already = match sqm {
            Some(Value::Bool(enabled)) => Some(*enabled),
            Some(Value::Object(object)) => object.get("enabled").and_then(Value::as_bool),
            _ => None,
        };
        if already == Some(p.enabled) {
            let skipped = json!({
                "skipped": true,
                "sqm": p.enabled,
                "reason": "already in the desired state; nothing was sent"
            });
            return Ok(Json(ToolOutput::from_value(&skipped).with_network(network)));
        }
        let envelope = self
            .write_in("set_sqm", &network, &p.enabled, |c, net, enabled| {
                Box::pin(c.set_sqm(*enabled, Some(net)))
            })
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Set guest network",
        description = concat!(
            "Turn the guest Wi-Fi network on or off, optionally renaming it (1 to 32 bytes). ",
            "Turning it off disconnects guest clients. Requires confirm=true after the user ",
            "agreed; without it nothing is sent. Sent exactly once: never retry or loop this ",
            "tool. network_id defaults to the account's only network. Secret values are ",
            "redacted."
        ),
        annotations(
            title = "Set guest network",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn set_guest_network(
        &self,
        Parameters(p): Parameters<SetGuestNetworkParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let name = match p.name.as_deref().map(str::trim) {
            None => None,
            Some(name) if name.is_empty() || name.len() > 32 => {
                return Err(ToolError::invalid_argument(
                    "name",
                    "must be 1 to 32 bytes after trimming",
                ));
            }
            Some(name) => Some(name.to_owned()),
        };
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let args = (p.enabled, name);
        let envelope = self
            .write_in(
                "set_guest_network",
                &network,
                &args,
                |c, net, (enabled, name)| {
                    Box::pin(c.set_guest_network(*enabled, name.as_deref(), Some(net)))
                },
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Set guest Wi-Fi password",
        description = concat!(
            "Change the guest Wi-Fi password (8 to 63 printable ASCII characters). Guest ",
            "clients must reconnect with the new password. Requires confirm=true after the user ",
            "agreed; without it nothing is sent. Sent exactly once: never retry or loop this ",
            "tool. network_id defaults to the account's only network. The password is never ",
            "logged and secret values are redacted from results."
        ),
        annotations(
            title = "Set guest Wi-Fi password",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn set_guest_password(
        &self,
        Parameters(p): Parameters<SetGuestPasswordParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        if !guest_password_ok(&p.password) {
            return Err(ToolError::invalid_argument(
                "password",
                "must be 8 to 63 printable ASCII characters",
            ));
        }
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in(
                "set_guest_password",
                &network,
                &p.password,
                |c, net, password| Box::pin(c.set_guest_password(password, Some(net))),
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Block a device",
        description = concat!(
            "Block a device from the network by its MAC address (as list_devices shows it): it ",
            "loses connectivity until unblocked. Requires confirm=true after the user agreed; ",
            "without it nothing is sent. Sent exactly once: never retry or loop this tool. ",
            "network_id defaults to the account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Block a device",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn block_device(
        &self,
        Parameters(p): Parameters<DeviceMacParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let mac = ids::device_mac(&p.device_mac)?;
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in_for(
                "block_device",
                "device_mac",
                &network,
                &mac,
                |c, net, mac| Box::pin(c.add_to_blacklist(mac, Some(net), None)),
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Unblock a device",
        description = concat!(
            "Remove a device from the network's block list by its MAC address (as list_devices ",
            "shows it), restoring its connectivity. Requires confirm=true after the user ",
            "agreed; without it nothing is sent. Sent exactly once: never retry or loop this ",
            "tool. network_id defaults to the account's only network. Secret values are ",
            "redacted."
        ),
        annotations(
            title = "Unblock a device",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn unblock_device(
        &self,
        Parameters(p): Parameters<DeviceMacParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let mac = ids::device_mac(&p.device_mac)?;
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in_for(
                "unblock_device",
                "device_mac",
                &network,
                &mac,
                |c, net, mac| Box::pin(c.remove_from_blacklist(mac, Some(net), None)),
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Pin the default channel temporarily",
        description = concat!(
            "Move the whole mesh to its default Wi-Fi channel for 1 to 120 minutes (the app's ",
            "'Use the default wifi channel' setup tool, meant to let a new node join). Clients ",
            "may briefly reconnect; automatic channel selection resumes afterwards. This is not ",
            "arbitrary channel selection: eero has no API to set a specific channel. Requires ",
            "confirm=true after the user agreed; without it nothing is sent. Sent exactly once: ",
            "never retry or loop this tool. network_id defaults to the account's only network. ",
            "Secret values are redacted."
        ),
        annotations(
            title = "Pin the default channel temporarily",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn pin_default_channel(
        &self,
        Parameters(p): Parameters<PinDefaultChannelParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        if !(1..=120).contains(&p.minutes) {
            return Err(ToolError::invalid_argument(
                "minutes",
                "must be between 1 and 120",
            ));
        }
        let seconds = p.minutes * 60;
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in(
                "pin_default_channel",
                &network,
                &seconds,
                |c, net, seconds| {
                    Box::pin(c.api().transport().resource(
                        &NODE_SETUP,
                        net,
                        None,
                        &[],
                        RequestBody::Form(vec![(
                            "default_channel_duration".to_owned(),
                            seconds.to_string(),
                        )]),
                    ))
                },
            )
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }

    #[tool(
        title = "Run a speed test",
        description = concat!(
            "Start a WAN speed test on the network (the app's Activity speed test). It runs on ",
            "the gateway and briefly uses the connection; read the result later with ",
            "list_speed_tests. Requires confirm=true after the user agreed; without it nothing ",
            "is sent. Sent exactly once: never retry or loop this tool. network_id defaults to ",
            "the account's only network. Secret values are redacted."
        ),
        annotations(
            title = "Run a speed test",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn run_speed_test(
        &self,
        Parameters(p): Parameters<NetworkWriteParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        confirmed(p.confirm)?;
        let choice = self.ids().network(p.network_id.as_ref())?;
        let network = self.resolve_network(choice).await?;
        let envelope = self
            .write_in("run_speed_test", &network, &(), |c, net, ()| {
                Box::pin(c.run_speed_test(Some(net)))
            })
            .await?;
        Ok(Json(
            ToolOutput::from_envelope(&envelope).with_network(network),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_confirm_gate_refuses_false_and_accepts_true() {
        assert_eq!(
            confirmed(false).expect_err("must refuse"),
            ToolError::confirmation_required()
        );
        assert!(confirmed(true).is_ok());
    }

    #[test]
    fn guest_passwords_follow_the_eero_rule() {
        assert!(guest_password_ok("12345678"));
        assert!(guest_password_ok(&"a".repeat(63)));
        assert!(!guest_password_ok("short"));
        assert!(!guest_password_ok(&"a".repeat(64)));
        assert!(!guest_password_ok("with\ttab"));
        assert!(!guest_password_ok("with\nnewline"));
        assert!(!guest_password_ok("non-ascii-\u{e9}"));
    }
}
