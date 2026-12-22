use super::{Client, LEGACY, PROFILE, Sandbox, enable, json, setup};

#[test]
fn mcp_001_template_save_and_preview_are_not_published_as_tools() {
    let sandbox = Sandbox::new("mcp-template-save");
    setup(&sandbox);
    enable(&sandbox);
    let mut client = Client::start(&sandbox, PROFILE, false);
    assert_eq!(client.handshake()["result"]["protocolVersion"], LEGACY);
    let list = client.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().expect("工具列表");
    assert!(tools.iter().all(|tool| {
        !matches!(
            tool["name"].as_str(),
            Some("llm_template-save" | "llm_template-preview")
        )
    }));
    client.finish();
}
