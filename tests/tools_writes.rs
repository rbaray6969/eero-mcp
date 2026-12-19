//! The writes group (fork addition): the gate, the confirm authorization, the exact wire shape
//! of every write, the never-retry rule, and the read-compare-skip of `set_sqm`.
//!
//! Every write mock is mounted above the harness's write tripwire with `.expect(n)`: an
//! unexpected write, an extra retry or a missing request fails the test when the mock drops.

mod common;

use common::{
    ExactQuery, Harness, authed_write, fixture, form_body, json_response, json_status, mount_write,
    session_cookie, user_token_header,
};
use rmcp::model::ErrorCode as McpErrorCode;
use rmcp::{ServiceError, object};
use serde_json::{Value, json};
use wiremock::Mock;
use wiremock::matchers::{body_string, method, path};

/// The 12 write tools, registered only with `EERO_MCP_ALLOW_WRITES=1`.
const WRITE_CATALOGUE: [&str; 12] = [
    "reboot_eero",
    "reboot_network",
    "set_eero_led",
    "set_eero_led_brightness",
    "set_eero_location",
    "set_sqm",
    "set_guest_network",
    "set_guest_password",
    "block_device",
    "unblock_device",
    "pin_default_channel",
    "run_speed_test",
];

const NETWORK: &str = "/2.2/networks/network-0001";
const EERO: &str = "/2.2/eeros/eero-0001";
const MAC: &str = "aa:bb:cc:00:00:01";

fn accepted() -> String {
    fixture("writes", "accepted")
}

/// The error object's code.
fn code(error: &Value) -> &str {
    error["error"]["code"].as_str().unwrap_or_default()
}

// ===================== the gate =====================

#[tokio::test]
async fn a_default_server_lists_no_write_tool() -> anyhow::Result<()> {
    let h = Harness::start().await?;
    let tools = h.client.list_all_tools().await?;
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    for write in WRITE_CATALOGUE {
        assert!(
            !names.contains(&write),
            "{write} must not be listed by default"
        );
    }
    // The fork's radio read is always registered.
    assert!(names.contains(&"get_radio_settings"));
    Ok(())
}

#[tokio::test]
async fn calling_a_write_tool_on_a_default_server_is_a_protocol_error() -> anyhow::Result<()> {
    let h = Harness::start().await?;
    h.expect_no_requests().await;
    let error = h
        .client
        .call_tool(rmcp::model::CallToolRequestParams::new("reboot_network"))
        .await
        .expect_err("unknown tool");
    assert!(
        matches!(error, ServiceError::McpError(ref data) if data.code == McpErrorCode::INVALID_PARAMS),
        "{error:?}"
    );
    h.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn a_writes_server_lists_every_write_tool() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    let tools = h.client.list_all_tools().await?;
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    for write in WRITE_CATALOGUE {
        assert!(names.contains(&write), "{write} must be listed");
    }
    assert_eq!(names.len(), 54, "42 default tools + 12 writes");
    Ok(())
}

// ===================== confirm =====================

/// Valid required arguments for every write tool, each with `confirm: false`.
fn unconfirmed_calls() -> Vec<(&'static str, rmcp::model::JsonObject)> {
    vec![
        (
            "reboot_eero",
            object!({"eero_id": "eero-0001", "confirm": false}),
        ),
        ("reboot_network", object!({"confirm": false})),
        (
            "set_eero_led",
            object!({"eero_id": "eero-0001", "enabled": true, "confirm": false}),
        ),
        (
            "set_eero_led_brightness",
            object!({"eero_id": "eero-0001", "brightness": 50, "confirm": false}),
        ),
        (
            "set_eero_location",
            object!({"eero_id": "eero-0001", "location": "Office", "confirm": false}),
        ),
        ("set_sqm", object!({"enabled": true, "confirm": false})),
        (
            "set_guest_network",
            object!({"enabled": true, "confirm": false}),
        ),
        (
            "set_guest_password",
            object!({"password": "guest-pass-0001", "confirm": false}),
        ),
        (
            "block_device",
            object!({"device_mac": MAC, "confirm": false}),
        ),
        (
            "unblock_device",
            object!({"device_mac": MAC, "confirm": false}),
        ),
        (
            "pin_default_channel",
            object!({"minutes": 30, "confirm": false}),
        ),
        ("run_speed_test", object!({"confirm": false})),
    ]
}

#[tokio::test]
async fn confirm_false_refuses_every_write_before_any_request() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.expect_no_requests().await;
    for (tool, args) in unconfirmed_calls() {
        let error = h.call_err(tool, args).await?;
        assert_eq!(code(&error), "confirmation_required", "{tool}");
        assert_eq!(error["error"]["field"], "confirm", "{tool}");
    }
    h.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn a_missing_confirm_is_a_deserialization_error() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.expect_no_requests().await;
    let result = h.call("reboot_network", object!({})).await?;
    assert_eq!(result.is_error, Some(true));
    let text = result.content[0].as_text().expect("text").text.clone();
    assert!(
        text.starts_with("failed to deserialize parameters"),
        "{text}"
    );
    h.assert_no_requests().await;
    Ok(())
}

// ===================== the exact wire shape of each write =====================

#[tokio::test]
async fn reboot_eero_sends_one_exact_post() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{EERO}/reboot")).and(body_string("\"\"")),
        json_status(201, &json!({"meta": {"code": 201}, "data": {}})),
        1,
    )
    .await;
    let out = h
        .call_ok(
            "reboot_eero",
            object!({"eero_id": "eero-0001", "confirm": true}),
        )
        .await?;
    assert_eq!(out["network_id"], "network-0001");
    assert_eq!(
        h.targets().await,
        vec!["GET /2.2/networks", &format!("POST {EERO}/reboot")]
    );
    Ok(())
}

#[tokio::test]
async fn reboot_network_sends_one_exact_post() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{NETWORK}/reboot")).and(body_string("\"\"")),
        json_response(&accepted()),
        1,
    )
    .await;
    let out = h
        .call_ok("reboot_network", object!({"confirm": true}))
        .await?;
    assert_eq!(out["network_id"], "network-0001");
    assert_eq!(
        h.targets().await,
        vec!["GET /2.2/networks", &format!("POST {NETWORK}/reboot")]
    );
    Ok(())
}

#[tokio::test]
async fn set_eero_led_sends_the_form() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("PUT", &format!("{EERO}/led")).and(body_string(form_body("led_on", "true"))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "set_eero_led",
        object!({"eero_id": "eero-0001", "enabled": true, "confirm": true}),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn set_eero_led_brightness_sends_the_form_and_rejects_out_of_range() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("PUT", &format!("{EERO}/led"))
            .and(body_string(form_body("led_brightness", "42"))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "set_eero_led_brightness",
        object!({"eero_id": "eero-0001", "brightness": 42, "confirm": true}),
    )
    .await?;

    let refused = Harness::start_writes().await?;
    refused.expect_no_requests().await;
    for bad in [-1, 101] {
        let error = refused
            .call_err(
                "set_eero_led_brightness",
                object!({"eero_id": "eero-0001", "brightness": bad, "confirm": true}),
            )
            .await?;
        assert_eq!(code(&error), "invalid_argument");
        assert_eq!(error["error"]["field"], "brightness");
    }
    refused.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn set_eero_location_sends_the_trimmed_form() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("PUT", EERO).and(body_string(form_body("location", "Office"))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "set_eero_location",
        object!({"eero_id": "eero-0001", "location": "  Office  ", "confirm": true}),
    )
    .await?;

    let refused = Harness::start_writes().await?;
    refused.expect_no_requests().await;
    let error = refused
        .call_err(
            "set_eero_location",
            object!({"eero_id": "eero-0001", "location": "   ", "confirm": true}),
        )
        .await?;
    assert_eq!(code(&error), "invalid_argument");
    assert_eq!(error["error"]["field"], "location");
    refused.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn set_sqm_skips_when_the_state_already_matches() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    // The network fixture carries sqm: false; asking for false must not write.
    h.mount_get(NETWORK, &fixture("writes", "network"), 1).await;
    let out = h
        .call_ok("set_sqm", object!({"enabled": false, "confirm": true}))
        .await?;
    assert_eq!(out["data"]["skipped"], true);
    assert_eq!(out["network_id"], "network-0001");
    assert_eq!(
        h.targets().await,
        vec!["GET /2.2/networks", &format!("GET {NETWORK}")]
    );
    Ok(())
}

#[tokio::test]
async fn set_sqm_writes_the_query_form_when_the_state_differs() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    h.mount_get(NETWORK, &fixture("writes", "network"), 1).await;
    mount_write(
        &h.mock,
        Mock::given(method("PUT"))
            .and(path(format!("{NETWORK}/settings")))
            .and(user_token_header())
            .and(session_cookie())
            .and(ExactQuery::new(&[("sqm", "true")])),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok("set_sqm", object!({"enabled": true, "confirm": true}))
        .await?;
    assert_eq!(
        h.targets().await,
        vec![
            "GET /2.2/networks",
            &format!("GET {NETWORK}"),
            &format!("PUT {NETWORK}/settings?sqm=true"),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn set_guest_network_sends_the_form() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("PUT", &format!("{NETWORK}/guestnetwork"))
            .and(body_string(form_body("enabled", "true"))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "set_guest_network",
        object!({"enabled": true, "confirm": true}),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn set_guest_network_can_rename_and_rejects_a_bad_name() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("PUT", &format!("{NETWORK}/guestnetwork")).and(body_string(format!(
            "{}&{}",
            form_body("enabled", "true"),
            form_body("name", "Guests")
        ))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "set_guest_network",
        object!({"enabled": true, "name": "Guests", "confirm": true}),
    )
    .await?;

    let refused = Harness::start_writes().await?;
    refused.expect_no_requests().await;
    let error = refused
        .call_err(
            "set_guest_network",
            object!({"enabled": true, "name": "  ", "confirm": true}),
        )
        .await?;
    assert_eq!(code(&error), "invalid_argument");
    assert_eq!(error["error"]["field"], "name");
    refused.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn set_guest_password_sends_the_form_and_never_echoes_the_password() -> anyhow::Result<()> {
    let password = "guest-pass-0001";
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("PUT", &format!("{NETWORK}/guestnetwork/password"))
            .and(body_string(form_body("password", password))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok_hiding(
        "set_guest_password",
        object!({"password": password, "confirm": true}),
        &[password],
    )
    .await?;

    let refused = Harness::start_writes().await?;
    refused.expect_no_requests().await;
    let error = refused
        .call_err(
            "set_guest_password",
            object!({"password": "short", "confirm": true}),
        )
        .await?;
    assert_eq!(code(&error), "invalid_argument");
    assert_eq!(error["error"]["field"], "password");
    assert!(!error.to_string().contains("short"));
    refused.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn block_and_unblock_device_send_the_exact_requests() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    // One network-list read: rusteero caches it for 60 s, so the second call reuses it.
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{NETWORK}/blacklist"))
            .and(body_string(form_body("mac", MAC))),
        json_response(&accepted()),
        1,
    )
    .await;
    mount_write(
        &h.mock,
        authed_write("DELETE", &format!("{NETWORK}/blacklist/{MAC}")),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "block_device",
        object!({"device_mac": MAC, "confirm": true}),
    )
    .await?;
    h.call_ok(
        "unblock_device",
        object!({"device_mac": MAC, "confirm": true}),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn pin_default_channel_sends_seconds_and_rejects_out_of_range() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{NETWORK}/node_setup"))
            .and(body_string(form_body("default_channel_duration", "1800"))),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok(
        "pin_default_channel",
        object!({"minutes": 30, "confirm": true}),
    )
    .await?;

    let refused = Harness::start_writes().await?;
    refused.expect_no_requests().await;
    for bad in [0, 121] {
        let error = refused
            .call_err(
                "pin_default_channel",
                object!({"minutes": bad, "confirm": true}),
            )
            .await?;
        assert_eq!(code(&error), "invalid_argument");
        assert_eq!(error["error"]["field"], "minutes");
    }
    refused.assert_no_requests().await;
    Ok(())
}

#[tokio::test]
async fn run_speed_test_sends_one_exact_post() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{NETWORK}/speedtest")).and(body_string("\"\"")),
        json_response(&accepted()),
        1,
    )
    .await;
    h.call_ok("run_speed_test", object!({"confirm": true}))
        .await?;
    Ok(())
}

// ===================== never retry =====================

#[tokio::test]
async fn a_failed_write_is_never_retried() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{NETWORK}/reboot")).and(body_string("\"\"")),
        json_status(500, &json!({"meta": {"code": 500}, "data": {}})),
        1,
    )
    .await;
    let error = h
        .call_err("reboot_network", object!({"confirm": true}))
        .await?;
    assert_eq!(code(&error), "upstream_error");
    // Exactly one POST: the transport's GET retry and the read path's credential retry must
    // never apply to a write.
    assert_eq!(
        h.targets().await,
        vec!["GET /2.2/networks", &format!("POST {NETWORK}/reboot")]
    );
    Ok(())
}

#[tokio::test]
async fn an_authentication_failure_on_a_write_is_reported_not_retried() -> anyhow::Result<()> {
    let h = Harness::start_writes().await?;
    h.mount_single_network(1).await;
    mount_write(
        &h.mock,
        authed_write("POST", &format!("{NETWORK}/reboot")).and(body_string("\"\"")),
        json_status(
            401,
            &json!({"meta": {"code": 401, "error": "error.session.expired"}, "data": {}}),
        ),
        1,
    )
    .await;
    let error = h
        .call_err("reboot_network", object!({"confirm": true}))
        .await?;
    assert_eq!(code(&error), "authentication_required");
    assert_eq!(
        h.targets().await,
        vec!["GET /2.2/networks", &format!("POST {NETWORK}/reboot")]
    );
    Ok(())
}
