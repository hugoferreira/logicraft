use super::listen;
use crate::workbench::Workbench;
use eframe::egui::Context;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const TOKEN: &str = "window-test-token-0123456789";

/// A minimal MCP client over HTTP/1.1.
struct Client {
    authority: String,
    session: Option<String>,
    next_id: u64,
}

struct Response {
    status: u16,
    body: Value,
}

impl Client {
    fn new(url: &str) -> Self {
        let authority = url
            .strip_prefix("http://")
            .and_then(|rest| rest.strip_suffix("/mcp"))
            .expect("a loopback endpoint")
            .to_owned();
        Self {
            authority,
            session: None,
            next_id: 0,
        }
    }

    fn post(&mut self, token: Option<&str>, message: &Value) -> Response {
        let payload = message.to_string();
        let mut request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.authority,
            payload.len()
        );
        if let Some(token) = token {
            request.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        if let Some(session) = &self.session {
            request.push_str(&format!("Mcp-Session-Id: {session}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(&payload);

        let mut stream = TcpStream::connect(&self.authority).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let status = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            } else if name.eq_ignore_ascii_case("mcp-session-id") {
                self.session = Some(value.trim().to_owned());
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        Response {
            status,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let message =
            json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params});
        let response = self.post(Some(TOKEN), &message);
        assert_eq!(response.status, 200, "{method}: {}", response.body);
        response.body
    }

    fn initialize(&mut self) -> Value {
        let reply = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"},
            }),
        );
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        self.post(Some(TOKEN), &note);
        reply
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))["result"].clone()
    }
}

fn window() -> (Context, Workbench) {
    let ctx = Context::default();
    let editor = Workbench::new(&ctx, None, None);
    (ctx, editor)
}

#[test]
fn an_authorised_client_drives_the_window_between_its_frames() {
    let (ctx, mut editor) = window();
    let (inbox, url) = listen("127.0.0.1:0", &ctx, TOKEN, Duration::from_secs(20)).unwrap();
    let client = std::thread::spawn(move || {
        let mut client = Client::new(&url);
        let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        let refused = [
            client.post(None, &hello).status,
            client
                .post(Some("window-test-token-0000000000"), &hello)
                .status,
        ];
        let server = client.initialize();
        let tools = client.request("tools/list", json!({}));
        let emptied = client.call("new_circuit", json!({"discard_changes": true}));
        let placed = client.call(
            "add_components",
            json!({"components": [{"kind": "clock", "at": [40, 40]}]}),
        );
        let compact = client.request(
            "tools/call",
            json!({
                "name": "read_signals", "arguments": {"components": [0]},
                "_meta": {"logicraft.app/structuredOnly": true},
            }),
        );
        let failed = client.call("update_component", json!({"component": 9, "set": {}}));
        let document = client.request("resources/read", json!({"uri": "logicraft://circuit"}));
        (
            refused, server, tools, emptied, placed, compact, failed, document,
        )
    });
    // The interface thread answers between frames.
    while !client.is_finished() {
        inbox.answer(&mut editor, &ctx, None);
        std::thread::sleep(Duration::from_millis(1));
    }
    let (refused, server, tools, emptied, placed, compact, failed, document) =
        client.join().unwrap();

    assert_eq!(refused, [401, 401]);
    assert_eq!(server["result"]["serverInfo"]["name"], "logicraft");
    assert!(
        server["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("window is open")
    );
    assert_eq!(
        tools["result"]["tools"].as_array().unwrap().len(),
        crate::workbench::mcp::definitions().len()
    );
    assert_ne!(emptied["isError"], true);
    let added: Value =
        serde_json::from_str(placed["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(added["added"][0]["label"], "CLK1");
    // With a window, a reply ends with what is selected in it.
    assert!(
        placed["content"][1]["text"]
            .as_str()
            .unwrap()
            .contains("components [0]")
    );
    let compact = &compact["result"];
    assert_eq!(
        compact["structuredContent"]["components"][0]["component"],
        0
    );
    let content = compact["content"].as_array().unwrap();
    assert_eq!(content.len(), 1);
    assert!(
        content[0]["text"]
            .as_str()
            .unwrap()
            .contains("components [0]")
    );
    assert_eq!(failed["isError"], true);
    let text = document["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"kind\": \"clock\""), "{text}");

    assert_eq!(editor.mcp_document(), text);
}

#[test]
fn a_call_fails_when_the_window_draws_no_frame() {
    let (ctx, _editor) = window();
    let (_inbox, url) = listen("127.0.0.1:0", &ctx, TOKEN, Duration::from_millis(150)).unwrap();
    let mut client = Client::new(&url);
    client.initialize();
    let started = Instant::now();
    let result = client.call("get_status", json!({}));
    assert_eq!(result["isError"], true);
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("did not answer in time")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn the_endpoint_closes_with_its_window() {
    let (ctx, _editor) = window();
    let (inbox, url) = listen("127.0.0.1:0", &ctx, TOKEN, Duration::from_secs(1)).unwrap();
    let authority = Client::new(&url).authority;
    assert!(TcpStream::connect(&authority).is_ok());
    drop(inbox);
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(&authority).is_ok() {
        assert!(
            Instant::now() < deadline,
            "the endpoint still accepts connections"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn only_loopback_addresses_are_served() {
    let ctx = Context::default();
    for address in ["0.0.0.0:0", "192.168.1.10:8347", "example.com:80"] {
        let refusal = listen(address, &ctx, TOKEN, Duration::from_secs(1))
            .err()
            .unwrap_or_else(|| panic!("{address} was accepted"));
        assert!(refusal.contains("loopback"), "{refusal}");
    }
}

#[test]
fn a_quit_request_is_acknowledged_before_the_window_closes() {
    let (ctx, mut editor) = window();
    let (inbox, url) = listen("127.0.0.1:0", &ctx, TOKEN, Duration::from_secs(20)).unwrap();
    let client = std::thread::spawn(move || {
        let mut client = Client::new(&url);
        client.initialize();
        // The default circuit is saved, so the request is accepted.
        client.call("quit", json!({}))
    });
    // The interface thread answers between frames.
    while !client.is_finished() {
        inbox.answer(&mut editor, &ctx, None);
        std::thread::sleep(Duration::from_millis(1));
    }
    let reply = client.join().unwrap();
    assert_ne!(reply["isError"], true, "{reply}");
    let text = reply["content"][0]["text"].as_str().unwrap();
    let ack: Value = serde_json::from_str(text).unwrap();
    assert_eq!(ack, json!({"quit": true}));
    // The reply arrived before the window closed: the close is armed but
    // has not fired yet.
    assert!(editor.mcp_quit_armed());
    assert!(!editor.close_allowed());
    // The close follows once its delivery window has passed.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !editor.close_allowed() {
        assert!(Instant::now() < deadline, "the window never closed");
        inbox.answer(&mut editor, &ctx, None);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn stdio_can_edit_and_step_before_constructing_a_workbench() {
    use super::{Headless, HeadlessSession};
    use solidcraft_mcp_server::Tools as _;

    let mut transport = Headless {
        core: Some(HeadlessSession::new(None)),
        presentation: None,
        gpu: None,
        quit_exit_spawned: false,
    };
    let ctx = Context::default();
    let env = crate::workbench::mcp::Env {
        ctx: &ctx,
        gpu: None,
        headless: true,
    };
    let mut workbench = Workbench::headless(&ctx, None);
    let body = |reply: Value| {
        assert_ne!(reply["isError"], true, "{reply}");
        reply.get("structuredContent").cloned().unwrap_or_else(|| {
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
        })
    };
    let mut call = |name, args| {
        let without_window = body(transport.call(name, &args));
        let with_workbench = body(workbench.mcp_call(&env, name, &args));
        if name == "step" {
            // The threaded session may have recorded idle updates before the step.
            for key in ["steps", "kernel", "sample_current", "oscillating"] {
                assert_eq!(without_window[key], with_workbench[key], "{key}");
            }
        } else {
            assert_eq!(without_window, with_workbench, "{name}");
        }
        without_window
    };

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("evals/fixtures/broken-half-adder.logicraft");
    let opened = call("open_circuit", json!({"path": path}));
    assert_eq!(opened["components"], 6);
    let original = call("get_circuit", json!({"document": true}));
    let mut replacement: Value =
        serde_json::from_str(original["document"].as_str().unwrap()).unwrap();
    replacement["components"][4]["label"] = json!("Checked sum");
    assert_eq!(
        call("replace_circuit", json!({"document": replacement}))["components"],
        6
    );
    assert_eq!(call("step", json!({"count": 1}))["sample_current"], true);
    assert_eq!(call("undo", json!({}))["steps"], 1);
    assert_eq!(call("get_circuit", json!({"document": true})), original);
    assert_eq!(call("redo", json!({}))["steps"], 1);
    assert_eq!(
        call("get_circuit", json!({}))["components"][4]["label"],
        "Checked sum"
    );
    assert!(transport.presentation.is_none());

    let status = transport.call("get_status", &json!({}));
    assert_ne!(status["isError"], true, "{status}");
    assert!(transport.core.is_none());
    let presented = transport.presentation.as_ref().unwrap().0.mcp_document();
    let presented: Value = serde_json::from_str(&presented).unwrap();
    assert_eq!(presented["components"][4]["label"], "Checked sum");
}
