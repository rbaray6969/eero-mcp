//! The radio group (fork addition): `get_radio_settings` is registered in both modes, reads the
//! exact path with both credentials and no query, and never writes.

mod common;

use common::{Harness, fixture};
use rmcp::object;
use serde_json::Value;

const ROUTE: &str = "/2.2/networks/network-0001/radio_settings";

#[tokio::test]
async fn get_radio_settings_reads_the_exact_path_in_default_mode() -> anyhow::Result<()> {
    let h = Harness::start().await?;
    h.mount_single_network(1).await;
    h.mount_get(ROUTE, &fixture("writes", "radio_settings"), 1)
        .await;
    let out = h.call_ok("get_radio_settings", object!({})).await?;
    assert_eq!(out["network_id"], "network-0001");
    assert_eq!(out["data"][0]["radios"][0]["channel"], 1);
    assert_eq!(
        h.targets().await,
        vec!["GET /2.2/networks", &format!("GET {ROUTE}")]
    );
    Ok(())
}

#[tokio::test]
async fn get_radio_settings_is_listed_and_annotated_read_only_in_both_modes() -> anyhow::Result<()>
{
    for h in [Harness::start().await?, Harness::start_writes().await?] {
        let tools = h.client.list_all_tools().await?;
        let tool = tools
            .iter()
            .find(|tool| tool.name == "get_radio_settings")
            .expect("get_radio_settings is registered");
        let annotations = tool.annotations.as_ref().expect("annotations");
        assert_eq!(annotations.read_only_hint, Some(true));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(annotations.idempotent_hint, Some(true));
        assert_eq!(annotations.open_world_hint, Some(true));
        let properties = tool.input_schema["properties"]
            .as_object()
            .expect("properties");
        assert_eq!(
            properties.keys().collect::<Vec<_>>(),
            ["network_id"],
            "one optional input"
        );
    }
    Ok(())
}

#[tokio::test]
async fn get_radio_settings_rejects_a_bad_network_id_before_any_request() -> anyhow::Result<()> {
    let h = Harness::start().await?;
    h.expect_no_requests().await;
    let error = h
        .call_err("get_radio_settings", object!({"network_id": "../evil"}))
        .await?;
    assert_eq!(error["error"]["code"], "invalid_argument");
    let rendered = error.to_string();
    for leak in ["127.0.0.1", "test-token", "/2.2/"] {
        assert!(!rendered.contains(leak), "{leak} leaked: {rendered}");
    }
    h.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn get_radio_settings_passes_an_explicit_network_id() -> anyhow::Result<()> {
    let h = Harness::start().await?;
    h.mount_get(ROUTE, &fixture("writes", "radio_settings"), 1)
        .await;
    let out = h
        .call_ok(
            "get_radio_settings",
            object!({"network_id": "network-0001"}),
        )
        .await?;
    assert_eq!(out["network_id"], "network-0001");
    // No default-network resolution: the explicit id went straight to the read.
    assert_eq!(h.targets().await, vec![format!("GET {ROUTE}")]);
    Ok(())
}

/// The output schema is the shared output object, like every read tool's.
#[tokio::test]
async fn get_radio_settings_publishes_the_shared_output_object() -> anyhow::Result<()> {
    let h = Harness::start().await?;
    let tools = h.client.list_all_tools().await?;
    let tool = tools
        .iter()
        .find(|tool| tool.name == "get_radio_settings")
        .expect("registered");
    let output = tool.output_schema.as_ref().expect("outputSchema");
    assert_eq!(output["required"], serde_json::json!(["data"]));
    let _: Value = serde_json::to_value(output)?;
    Ok(())
}
