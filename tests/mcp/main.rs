//! Drives the built application as an MCP client does: over stdin and stdout
//! of `logic-workbench --mcp`, with the real simulation worker.
use logic_workbench::workbench::mcp::definitions;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// Longest wait for one reply or for the process to exit.
const PATIENCE: Duration = Duration::from_secs(30);
/// Set to `1` on a machine with a graphics adapter to test screenshots.
const GPU_ENV: &str = "LOGICRAFT_TEST_GPU";

struct Server {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: u64,
}

impl Server {
    fn start(arguments: &[&str]) -> Self {
        Self::start_with_data_dir(arguments, None)
    }

    fn start_with_data_dir(arguments: &[&str], directory: Option<&Path>) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_logic-workbench"));
        if let Some(directory) = directory {
            command
                .env("HOME", directory)
                .env("APPDATA", directory)
                .env("XDG_DATA_HOME", directory);
        }
        let mut child = command
            .arg("--mcp")
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the application starts");
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = mpsc::channel();
        // A reader thread lets a missing reply fail the test instead of blocking it.
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            stdin: child.stdin.take(),
            child,
            lines,
            next_id: 0,
        }
    }

    /// A started server after the MCP handshake.
    fn ready() -> Self {
        let mut server = Self::start(&[]);
        server.initialize();
        server
    }

    fn send_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }

    fn reply(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(PATIENCE)
            .expect("the server replies");
        serde_json::from_str(&line).expect("each output line is JSON")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send_line(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string(),
        );
        let reply = self.reply();
        assert_eq!(reply["id"], id, "{reply}");
        reply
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
        self.send_line(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        );
        reply
    }

    fn result(&mut self, tool: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        assert!(reply.get("error").is_none(), "{tool}: {reply}");
        reply["result"].clone()
    }

    /// The reply of a tool call that succeeds.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.result(tool, arguments);
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert_ne!(result["isError"], true, "{tool} failed: {text}");
        serde_json::from_str(text).unwrap_or_else(|_| panic!("{tool} replied {text}"))
    }

    /// Closes stdin and returns whether the process then exited cleanly.
    fn finish(mut self) -> bool {
        drop(self.stdin.take());
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => return false,
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_handshake_names_the_server_and_lists_every_tool() {
    let mut server = Server::start(&[]);
    let hello = server.initialize();
    let result = &hello["result"];
    assert_eq!(result["serverInfo"]["name"], "logicraft");
    assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(result["capabilities"]["tools"].is_object());
    assert!(result["capabilities"]["resources"].is_object());
    assert!(
        result["instructions"]
            .as_str()
            .unwrap()
            .contains("no window is attached")
    );

    let listed = server.request("tools/list", json!({}));
    let names = |tools: &[Value]| -> Vec<String> {
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        names(listed["result"]["tools"].as_array().unwrap()),
        names(&definitions())
    );
    assert!(server.finish(), "the server exits when its input closes");
}

#[test]
fn an_oversized_screenshot_returns_an_error_and_leaves_the_session_open() {
    if std::env::var(GPU_ENV).as_deref() != Ok("1") {
        eprintln!("skipped: set {GPU_ENV}=1 to draw screenshots");
        return;
    }
    let mut server = Server::ready();
    server.call("set_simulation", json!({"running":false}));
    let document = server.call("get_circuit", json!({}));
    let failed = server.result("screenshot", json!({"width":4096,"height":480,"scale":3}));
    assert_eq!(failed["isError"], true);
    let message = failed["content"][0]["text"].as_str().unwrap();
    assert!(
        message.contains("12288") && message.contains("texture limit"),
        "{message}"
    );
    assert_eq!(server.call("get_circuit", json!({})), document);

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("after-rejection.png");
    let captured = server.result(
        "screenshot",
        json!({"width":960,"height":650,"scale":0.5,"path":path}),
    );
    assert_ne!(captured["isError"], true, "{captured}");
    assert_eq!(captured["content"][0]["mimeType"], "image/png");
    assert_eq!(image::image_dimensions(path).unwrap(), (480, 325));
    assert!(server.finish());
}

#[test]
fn a_circuit_is_built_simulated_saved_and_read_back() {
    let mut server = Server::ready();
    server.call("new_circuit", json!({"discard_changes": true}));
    server.call(
        "add_components",
        json!({"components": [
            {"kind": "input", "at": [0, 0], "label": "A"},
            {"kind": "not", "at": [120, 0]},
            {"kind": "output", "at": [280, 0], "label": "Y"},
        ]}),
    );
    server.call(
        "connect",
        json!({"links": [
            {"from": {"component": 0}, "to": {"component": 1, "pin": "In"}},
            {"from": {"component": 1, "pin": "Out"}, "to": {"component": 2}},
        ]}),
    );
    let table = server.call("truth_table", json!({}));
    assert_eq!(table["rows"], json!([[["0"], ["1"]], [["1"], ["0"]]]));

    // The worker thread applies the input before the reading is taken.
    for level in [1, 0, 1] {
        server.call(
            "set_inputs",
            json!({"values": [{"component": 0, "value": level}]}),
        );
        let read = server.call("read_signals", json!({"components": [2]}));
        assert_eq!(read["components"][0]["value"]["value"], 1 - level);
    }

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("inverter.logicraft");
    server.call("save_circuit", json!({"path": path}));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["components"].as_array().unwrap().len(), 3);
    let resource = server.request("resources/read", json!({"uri": "logicraft://circuit"}));
    let document: Value =
        serde_json::from_str(resource["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(document, saved);

    server.call("new_circuit", json!({"domain": "analog"}));
    let reopened = server.call("open_circuit", json!({"path": path}));
    assert_eq!(
        (&reopened["components"], &reopened["domain"]),
        (&json!(3), &json!("digital"))
    );
    assert!(server.finish());
}

#[test]
fn a_narrow_screenshot_preserves_the_canvas_and_side_panels() {
    if std::env::var(GPU_ENV).as_deref() != Ok("1") {
        eprintln!("skipped: set {GPU_ENV}=1 to draw screenshots");
        return;
    }
    let mut server = Server::ready();
    server.call("set_simulation", json!({"running":false}));
    let document = server.call("get_circuit", json!({}));
    let panels = server.call("set_view", json!({}))["panels"].clone();
    assert_eq!(panels["library"], true);
    assert_eq!(panels["inspector"], true);
    let folder = tempfile::tempdir().unwrap();
    let mut capture = |name: &str, width, height, scale| {
        let path = folder.path().join(name);
        let reply = server.result(
            "screenshot",
            json!({"width":width,"height":height,"scale":scale,"fit":true,"path":path}),
        );
        assert_ne!(reply["isError"], true, "{reply}");
        image::open(path).unwrap().to_rgb8()
    };
    let regular = capture("regular.png", 940.0, 940.0, 1.0);
    let narrow = capture("narrow.png", 480.0, 480.0, 1.0);
    assert_eq!(narrow.dimensions(), (480, 480));
    // At one quarter of the image height, these samples are inside the
    // library, the left side of the canvas, and the Inspector. Compare the
    // fills of the same layout in both images, away from text and wires.
    for column in [20, 38, 92] {
        let regular_fill = regular.get_pixel(regular.width() * column / 100, regular.height() / 4);
        let narrow_fill = narrow.get_pixel(narrow.width() * column / 100, narrow.height() / 4);
        assert_eq!(narrow_fill, regular_fill, "fill at {column}% of the width");
    }
    let scaled = capture("scaled.png", 960.5, 480.5, 1.5);
    assert_eq!(scaled.dimensions(), (1441, 721));
    assert_eq!(server.call("get_circuit", json!({})), document);
    assert_eq!(server.call("set_view", json!({}))["panels"], panels);
    assert!(server.finish());
}

#[test]
fn a_file_argument_opens_at_startup_and_clocks_advance_on_the_worker() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("counter.logicraft");
    let mut author = Server::ready();
    author.call(
        "open_example",
        json!({"id": "digital:Automatic counter", "discard_changes": true}),
    );
    author.call("save_circuit", json!({"path": path}));
    assert!(author.finish());

    let mut server = Server::start(&[path.to_str().unwrap()]);
    server.initialize();
    let status = server.call("get_status", json!({}));
    assert_eq!(status["title"], "counter");
    assert_eq!(status["window"], false);
    let circuit = server.call("get_circuit", json!({"wires": false}));
    let output = circuit["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|component| component["label"] == "Q")
        .expect("the counter has an output Q")["index"]
        .clone();
    let count = |server: &mut Server| {
        server.call("read_signals", json!({"components": [output]}))["components"][0]["value"]
            ["value"]
            .as_u64()
            .expect("Q has a value")
    };

    // Two steps are a falling and a rising clock edge: one count.
    server.call("set_simulation", json!({"running": false}));
    let before = count(&mut server);
    let stepped = server.call("step", json!({"count": 2}));
    assert_eq!(stepped["running"], false);
    assert_eq!(count(&mut server), (before + 1) % 16);
    server.call("step", json!({"count": 6}));
    assert_eq!(count(&mut server), (before + 4) % 16);

    let waited = server.call("wait", json!({"ms": 20}));
    assert_eq!(waited["title"], "counter");
    assert!(server.finish());
}

#[test]
fn bad_input_is_answered_and_the_session_continues() {
    let mut server = Server::ready();
    server.send_line("{not json");
    assert_eq!(server.reply()["error"]["code"], -32700);

    let unknown = server.request("tools/call", json!({"name": "bogus", "arguments": {}}));
    assert_eq!(unknown["error"]["code"], -32602);
    let mistyped = server.request(
        "tools/call",
        json!({"name": "step", "arguments": {"count": "many"}}),
    );
    assert_eq!(mistyped["error"]["code"], -32602);
    assert!(
        mistyped["error"]["message"]
            .as_str()
            .unwrap()
            .contains("count")
    );

    let failed = server.result(
        "open_circuit",
        json!({"path": "/no/such/file.logicraft", "discard_changes": true}),
    );
    assert_eq!(failed["isError"], true);
    let absent = server.request("resources/read", json!({"uri": "logicraft://nothing"}));
    assert!(absent["error"].is_object());

    assert_eq!(server.call("get_status", json!({}))["title"], "Half-adder");
    assert!(server.finish());
}

#[test]
fn a_screenshot_uses_the_open_definition_title_and_run_state() {
    if std::env::var(GPU_ENV).as_deref() != Ok("1") {
        eprintln!("skipped: set {GPU_ENV}=1 to draw screenshots");
        return;
    }
    let mut server = Server::ready();
    let circuit = server.call("get_circuit", json!({"wires":false}));
    let gate = &circuit["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|component| component["kind"] == "xor")
        .expect("the starting half adder has an XOR gate")["index"];
    server.call(
        "subcircuit",
        json!({"action":"extract","name":"Sum block","components":[gate]}),
    );
    server.call("set_simulation", json!({"running":true}));
    server.call(
        "subcircuit",
        json!({"action":"edit","definition":"Sum block"}),
    );
    server.call("set_simulation", json!({"running":false}));

    let result = server.result("screenshot", json!({"width":960,"height":650,"fit":true}));
    assert_ne!(result["isError"], true, "{result}");
    assert_eq!(result["content"][0]["mimeType"], "image/png");
    assert_eq!(
        result["content"][1]["text"],
        "960 × 650 px screenshot of “Sum block”, simulation paused"
    );
    assert_eq!(server.call("get_status", json!({}))["title"], "Sum block");
    server.call("subcircuit", json!({"action":"cancel"}));
    let parent = server.call("get_status", json!({}));
    assert_eq!(parent["title"], "Half-adder");
    assert_eq!(parent["running"], true);
    assert!(server.finish());
}

#[test]
fn a_screenshot_is_a_png_of_the_requested_size() {
    if std::env::var(GPU_ENV).as_deref() != Ok("1") {
        eprintln!("skipped: set {GPU_ENV}=1 to draw screenshots");
        return;
    }
    let mut server = Server::ready();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("shots").join("adder.png");
    let result = server.result(
        "screenshot",
        json!({"width": 800, "height": 600, "scale": 2, "path": path}),
    );
    assert_ne!(result["isError"], true, "{result}");
    assert_eq!(result["content"][0]["type"], "image");
    assert_eq!(result["content"][0]["mimeType"], "image/png");
    assert!(
        result["content"][1]["text"]
            .as_str()
            .unwrap()
            .starts_with("1600 × 1200 px")
    );
    let png = std::fs::read(&path).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    // Width and height are the first fields of the IHDR chunk.
    assert_eq!(&png[16..24], [0, 0, 6, 64, 0, 0, 4, 176]);
    assert!(server.finish());
}

#[test]
fn subcircuit_library_remembers_nested_files_and_places_same_named_circuits() {
    let temp = tempfile::tempdir().unwrap();
    let storage = temp.path().join("settings");
    let library = temp.path().join("library");
    let paths = [
        (
            Path::new("Inputs").join("Fast").join("Gate.logicraft"),
            "Fast input",
        ),
        (Path::new("Logic").join("Gate.logicraft"), "Logic input"),
    ];
    for (relative, label) in &paths {
        let file = library.join(relative);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            json!({
                "format": "logicraft", "version": 2, "domain": "digital",
                "components": [
                    {"kind": "input", "at": [0, 0], "label": label},
                    {"kind": "output", "at": [200, 0], "label": "Output"},
                ],
                "wires": [[0, 0, 200, 0]],
            })
            .to_string(),
        )
        .unwrap();
    }
    std::fs::write(library.join("Notes.txt"), "not a native circuit").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&library, library.join("junction")).unwrap();

    let start = || {
        let mut server = Server::start_with_data_dir(&[], Some(&storage));
        server.initialize();
        server
    };
    let mut server = start();
    let chosen = server.call(
        "subcircuit",
        json!({"action": "set_library", "folder": library}),
    );
    assert_eq!(chosen["entries"].as_array().unwrap().len(), 2, "{chosen}");
    assert!(server.finish());

    let mut server = start();
    let found = server.call("subcircuit", json!({"action": "library", "query": "gAtE"}));
    assert_eq!(found, chosen);
    for (entry, (relative, _)) in found["entries"].as_array().unwrap().iter().zip(&paths) {
        assert_eq!(entry["name"], "Gate.logicraft");
        assert_eq!(
            Path::new(entry["relative_path"].as_str().unwrap()),
            relative
        );
        assert_eq!(
            Path::new(entry["file"].as_str().unwrap()),
            library.canonicalize().unwrap().join(relative)
        );
    }
    let fast = server.call("subcircuit", json!({"action": "library", "query": "FAST"}));
    assert_eq!(fast["entries"], json!([found["entries"][0]]));

    let unchanged = server.result(
        "subcircuit",
        json!({"action": "set_library", "folder": temp.path().join("missing")}),
    );
    assert_eq!(unchanged["isError"], true);
    assert_eq!(
        server.call("subcircuit", json!({"action": "library"})),
        found
    );

    server.call("new_circuit", json!({"discard_changes": true}));
    let placed = server.call(
        "add_components",
        json!({"components": [
            {"kind": "subcircuit", "file": found["entries"][0]["file"], "at": [0, 0]},
            {"kind": "subcircuit", "file": found["entries"][1]["file"], "at": [500, 0]},
        ]}),
    );
    let added = placed["added"].as_array().unwrap();
    assert_eq!(added.len(), paths.len(), "{placed}");
    for (component, (_, label)) in added.iter().zip(&paths) {
        assert!(
            component["pins"]
                .as_array()
                .unwrap()
                .iter()
                .any(|pin| pin["name"] == *label),
            "{component}"
        );
    }

    std::fs::rename(&library, temp.path().join("moved-library")).unwrap();
    let missing = server.call("subcircuit", json!({"action": "library"}));
    assert_eq!(missing["folder"], chosen["folder"]);
    assert_eq!(missing["entries"], json!([]));
    assert!(
        missing["error"]
            .as_str()
            .unwrap()
            .contains("Could not read")
    );
    assert!(server.finish());
}

#[test]
fn a_quit_request_is_acknowledged_then_the_session_exits() {
    let mut server = Server::ready();
    let reply = server.call("quit", json!({}));
    assert_eq!(reply, json!({"quit": true}));
    // The session exits on its own, without its input closing first.
    let deadline = Instant::now() + PATIENCE;
    loop {
        match server.child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "the session exits cleanly");
                return;
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => panic!("the session is still running after an acknowledged quit"),
        }
    }
}

#[test]
fn revised_tools_advertise_schemas_and_preserve_text_alongside_structured_results() {
    let mut server = Server::ready();
    let listed = server.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    let scope = tools
        .iter()
        .find(|tool| tool["name"] == "scope_control")
        .unwrap();
    let props = &scope["outputSchema"]["properties"];
    assert_eq!(props["waiting_for_trigger"]["type"], "boolean");
    assert_eq!(props["trigger"]["properties"]["mode"]["enum"][3], "single");

    for (tool, args) in [
        ("describe_component", json!({"kinds": ["mux", "clock"]})),
        ("step", json!({"observe": {"components": [0]}})),
        ("scope_configure", json!({"open": true})),
        (
            "scope_control",
            json!({"mode": "single", "source": {"component": 0}}),
        ),
    ] {
        let result = server.result(tool, args);
        assert_ne!(result["isError"], true, "{tool}: {result}");
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(result["structuredContent"].is_object(), "{tool}: {result}");
        assert_eq!(result["structuredContent"], text);
    }
    assert!(server.finish());
}

#[test]
fn structured_clients_can_skip_the_text_copy_without_changing_other_calls() {
    let mut server = Server::ready();
    for (name, arguments) in [
        ("describe_component", json!({"kinds": ["mux", "clock"]})),
        ("get_status", json!({})),
        ("step", json!({"observe": {"components": [9999]}})),
    ] {
        let reply = server.request(
            "tools/call",
            json!({
                "name": name, "arguments": arguments,
                "_meta": {"logicraft.app/structuredOnly": true},
            }),
        );
        let result = &reply["result"];
        match name {
            "describe_component" => {
                assert_eq!(result["content"], json!([]));
                assert_eq!(
                    result["structuredContent"]["components"]
                        .as_array()
                        .unwrap()
                        .len(),
                    2
                );
                let legacy = server.result(name, arguments);
                assert_eq!(legacy["structuredContent"], result["structuredContent"]);
                assert!(legacy["content"][0]["text"].is_string());
            }
            "get_status" => assert!(result["content"][0]["text"].is_string()),
            _ => {
                assert_eq!(result["isError"], true);
                assert!(result["content"][0]["text"].is_string());
            }
        }
    }
    assert!(server.finish());
}
