//! The real program over stdin and stdout, with no Scribe to talk to. The
//! calls that reach one are in `windows_pipe.rs` (over the real pipe) and in
//! `src/server.rs` (every system, with a fake).

mod common;

use common::{error_text, unused_copy, Assistant};
use scribe_assistant_wire::{tool_definitions, ToolError, INSTRUCTIONS};
use serde_json::{json, Value};

fn listed(answer: &Value) -> &Value {
    &answer["result"]["tools"]
}

fn all_tools() -> Value {
    serde_json::to_value(tool_definitions()).unwrap()
}

/// Every version that starts with `initialize`.
#[test]
fn an_older_client_gets_its_handshake() {
    for version in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        let mut assistant = Assistant::start(Some("scribe_k"), &unused_copy("old"));
        assistant.send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": version, "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}}),
        );
        let answer = assistant.receive();
        assert_eq!(answer["id"], 1);
        let result = &answer["result"];
        assert_eq!(result["protocolVersion"], version);
        assert_eq!(result["serverInfo"]["name"], "scribe");
        assert_eq!(result["instructions"], INSTRUCTIONS);
        assert!(result["capabilities"]["tools"].is_object(), "{answer}");

        assistant.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        assistant.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        assert_eq!(listed(&assistant.receive()), &all_tools(), "{version}");

        assistant.send(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "search_transcripts", "arguments": {}}}));
        assert_eq!(
            error_text(&assistant.receive()),
            ToolError::not_running().message
        );
        assistant.finish();
    }
}

#[test]
fn a_new_client_needs_no_handshake() {
    let mut assistant = Assistant::start(Some("scribe_k"), &unused_copy("new"));
    let answer = assistant.request(1, "server/discover", json!({}));
    let result = &answer["result"];
    assert_eq!(result["instructions"], INSTRUCTIONS);
    let versions = result["supportedVersions"].as_array().unwrap();
    for version in ["2024-11-05", "2025-11-25", "2026-07-28"] {
        assert!(versions.contains(&json!(version)), "{answer}");
    }

    let answer = assistant.request(2, "tools/list", json!({}));
    assert_eq!(listed(&answer), &all_tools());
    assistant.finish();
}

/// A new client may skip `server/discover` too.
#[test]
fn a_call_can_be_the_first_message() {
    let mut assistant = Assistant::start(Some("scribe_k"), &unused_copy("first"));
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::not_running().message);
    assistant.finish();
}

#[test]
fn with_scribe_closed_the_tools_are_listed_and_every_call_says_so() {
    let mut assistant = Assistant::start(Some("scribe_k"), &unused_copy("closed"));
    let answer = assistant.request(1, "tools/list", json!({}));
    assert_eq!(listed(&answer), &all_tools());
    for (id, tool) in (2..).zip(tool_definitions()) {
        let answer = assistant.call(id, &tool.name, json!({}));
        assert_eq!(error_text(&answer), ToolError::not_running().message);
    }
    assistant.finish();
}

#[test]
fn without_a_key_the_tools_are_listed_and_every_call_says_so() {
    for key in [None, Some("")] {
        let mut assistant = Assistant::start(key, &unused_copy("no-key"));
        let answer = assistant.request(1, "tools/list", json!({}));
        assert_eq!(listed(&answer), &all_tools());
        let answer = assistant.call(2, "get_scribe_info", json!({"subject": "words"}));
        assert_eq!(error_text(&answer), ToolError::no_key().message);
        assistant.finish();
    }
}

#[test]
fn a_copys_name_that_is_none_reaches_no_scribe() {
    let mut assistant = Assistant::start(Some("scribe_k"), r"..\com.natkins.scribe");
    let answer = assistant.call(1, "search_transcripts", json!({}));
    assert_eq!(error_text(&answer), ToolError::not_running().message);
    assistant.finish();
}

#[test]
fn an_unknown_tool_is_a_protocol_error() {
    let mut assistant = Assistant::start(Some("scribe_k"), &unused_copy("unknown"));
    let answer = assistant.call(1, "delete_note", json!({}));
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    assistant.finish();
}

/// A client may start the program only to see that it is there.
#[test]
fn it_ends_when_the_assistant_leaves_without_a_word() {
    Assistant::start(None, &unused_copy("silent")).finish();
}
