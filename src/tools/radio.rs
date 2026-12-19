//! The radio group (fork addition): the radio-settings read, always registered.
//!
//! | # | Tool | Endpoint | Inputs (optional unless marked) |
//! |---|---|---|---|
//! | 41 | `get_radio_settings` | `GET networks/{id}/radio_settings` | `network_id` |
//!
//! rusteero 3.0.x does not port this endpoint (the Python SDK does not expose it either); the
//! unofficial eero Desktop app documents it under Settings › Advanced networking › Wireless
//! settings: the response reports the channel and power per eero radio, shown as-is. The route
//! constant below is the fork's own, resolved through rusteero's public transport exactly like
//! rusteero's own endpoint tables resolve theirs. This is a read: it never changes a radio.

use reqwest::Method;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{Json, tool, tool_router};
use rusteero::routes::{ApiVersion, Resource};
use rusteero::transport::RequestBody;

use crate::errors::ToolError;
use crate::output::ToolOutput;
use crate::params::NetworkParams;
use crate::server::EeroMcp;

/// `GET /2.2/networks/{id}/radio_settings` — channel and power per eero radio, as eero reports
/// them. Never published as a named link on the network envelope, so no link preference.
static RADIO_SETTINGS: Resource = Resource {
    method: Method::GET,
    version: ApiVersion::V2_2,
    template: "networks/{id}/radio_settings",
    link: None,
};

#[tool_router(router = radio_router, vis = "pub(crate)")]
impl EeroMcp {
    #[tool(
        title = "Get radio settings",
        description = concat!(
            "Report the current Wi-Fi channel and transmit power of every radio on every eero ",
            "node of a network, exactly as eero reports them (the app's Wireless settings ",
            "report). Use it to see which channels the mesh is sitting on right now, per node ",
            "and per band. network_id defaults to the account's only network. This only reads: ",
            "eero selects channels automatically and no tool can set an arbitrary channel. ",
            "Secret values are redacted."
        ),
        annotations(
            title = "Get radio settings",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_radio_settings(
        &self,
        Parameters(p): Parameters<NetworkParams>,
    ) -> Result<Json<ToolOutput>, ToolError> {
        self.network_read(p.network_id.as_ref(), |c, net| {
            Box::pin(c.api().transport().resource(
                &RADIO_SETTINGS,
                net,
                None,
                &[],
                RequestBody::None,
            ))
        })
        .await
    }
}
