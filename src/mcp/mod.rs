//! Model Context Protocol transports for the workbench tools: a session
//! without a window over stdio, and the open window over loopback HTTP.
use crate::workbench::Workbench;
use crate::workbench::mcp::{
    Env, Gpu, HeadlessSession, INSTRUCTIONS, MAX_WAIT_MS, QUIT_DELAY, definitions, tool_definition,
};
use eframe::egui::Context;
use eframe::egui_wgpu::wgpu;
use serde_json::{Value, json};
use solidcraft_mcp_server::http::{bind_loopback, endpoint_url, parse_loopback_addr};
use solidcraft_mcp_server::{
    Contents, HttpConfig, Info, ProgressReporter, Server, Tools, text_result,
};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// Environment variable that supplies the HTTP bearer token.
pub const TOKEN_ENV: &str = "LOGICRAFT_MCP_TOKEN";
/// The address `--mcp-http` binds when none is given.
pub const DEFAULT_HTTP_ADDRESS: &str = "127.0.0.1:8347";

const MIN_TOKEN_LENGTH: usize = 16;
const MAX_REQUEST_BYTES: usize = 80 << 20;
const WINDOW_REPLY_TIMEOUT: Duration = Duration::from_secs(120);
const CIRCUIT_RESOURCE: &str = "logicraft://circuit";
const DEFAULT_WAIT_MS: u64 = 250;

fn info() -> Info {
    Info {
        name: "logicraft",
        title: "Logicraft",
        version: env!("CARGO_PKG_VERSION"),
        max_line: MAX_REQUEST_BYTES,
    }
}

fn resources() -> Vec<Value> {
    vec![json!({
        "uri": CIRCUIT_RESOURCE,
        "name": "Open circuit",
        "description": "The open circuit as a native .logicraft document",
        "mimeType": "application/json",
    })]
}

fn structured_only(metadata: &Value) -> bool {
    metadata["logicraft.app/structuredOnly"] == true
}

/// Sleeps for the duration a `wait` call asks for. The pause happens on the
/// transport's thread so a window keeps drawing.
fn pause(name: &str, args: &Value) {
    if name == "wait" {
        let ms = args
            .get("ms")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_WAIT_MS)
            .min(MAX_WAIT_MS);
        std::thread::sleep(Duration::from_millis(ms));
    }
}

// ---------------------------------------------------------------------------
// Session without a window
// ---------------------------------------------------------------------------

struct Headless {
    core: Option<HeadlessSession>,
    presentation: Option<(Workbench, Context)>,
    /// Created by the first screenshot. `Err` records why none is available.
    gpu: Option<Result<Gpu, String>>,
    /// Whether the delayed exit for an acknowledged `quit` is already running.
    quit_exit_spawned: bool,
}

impl Headless {
    fn gpu(&mut self) -> Option<Gpu> {
        self.gpu.get_or_insert_with(offscreen_gpu).clone().ok()
    }
}

fn offscreen_gpu() -> Result<Gpu, String> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        ..Default::default()
    }))
    .map_err(|error| format!("No graphics adapter is available: {error}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Logicraft MCP screenshots"),
        ..Default::default()
    }))
    .map_err(|error| format!("The graphics device could not be opened: {error}"))?;
    Ok(Gpu { device, queue })
}

impl Tools for Headless {
    fn instructions(&self) -> String {
        format!(
            "{INSTRUCTIONS}\n\nSession: no window is attached; `screenshot` draws the same view offscreen."
        )
    }

    fn list(&mut self) -> Vec<Value> {
        definitions()
    }

    fn definition(&mut self, name: &str) -> Option<Value> {
        tool_definition(name)
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        self.call_with_metadata(name, args, &Value::Null, None)
    }

    fn call_with_metadata(
        &mut self,
        name: &str,
        args: &Value,
        metadata: &Value,
        _: Option<&ProgressReporter>,
    ) -> Value {
        pause(name, args);
        let structured = structured_only(metadata);
        if let Some(core) = &mut self.core
            && let Some(reply) = core.call(name, args, structured)
        {
            return reply;
        }
        let gpu = if name == "screenshot" {
            match self.gpu() {
                Some(gpu) => Some(gpu),
                None => {
                    let reason = match &self.gpu {
                        Some(Err(reason)) => reason.clone(),
                        _ => "No graphics device is available.".into(),
                    };
                    return text_result(reason, true);
                }
            }
        } else {
            None
        };
        let (editor, ctx) = self.presentation.get_or_insert_with(|| {
            let ctx = Context::default();
            let editor = self
                .core
                .take()
                .expect("headless session is initialized")
                .present(&ctx);
            (editor, ctx)
        });
        let env = Env {
            ctx,
            gpu,
            headless: true,
        };
        let result = editor.mcp_call_with_content(&env, name, args, structured);
        if editor.mcp_quit_armed() && !self.quit_exit_spawned {
            // The transport writes the reply after this returns. Give it
            // a grace period before exiting.
            self.quit_exit_spawned = true;
            std::thread::spawn(|| {
                std::thread::sleep(QUIT_DELAY);
                std::process::exit(0);
            });
        }
        result
    }

    fn resources(&self) -> Vec<Value> {
        resources()
    }

    fn read_resource(&mut self, uri: &str) -> Option<Result<Contents, String>> {
        (uri == CIRCUIT_RESOURCE).then(|| {
            Ok(Contents::Text {
                mime_type: "application/json".into(),
                text: self.core.as_ref().map_or_else(
                    || self.presentation.as_ref().unwrap().0.mcp_document(),
                    HeadlessSession::document,
                ),
            })
        })
    }
}

/// Serves the tools over stdin and stdout until stdin closes. `file` is the
/// circuit to open first.
pub fn serve_stdio(file: Option<PathBuf>) -> io::Result<()> {
    let mut server = Server::new(
        info(),
        Headless {
            core: Some(HeadlessSession::new(file)),
            presentation: None,
            gpu: None,
            quit_exit_spawned: false,
        },
    );
    server.serve(io::stdin().lock(), io::stdout().lock())
}

// ---------------------------------------------------------------------------
// Open window
// ---------------------------------------------------------------------------

enum Ask {
    Call(String, Value, bool),
    Document,
}

struct Request {
    ask: Ask,
    reply: Sender<Value>,
}

/// The window's end of the HTTP transport. The workbench answers its
/// requests between frames.
pub struct Inbox {
    requests: Receiver<Request>,
    stop: Arc<AtomicBool>,
}

impl Drop for Inbox {
    /// Closes the endpoint with its window.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Inbox {
    /// Answers every request that has arrived.
    pub fn answer(&self, editor: &mut Workbench, ctx: &Context, gpu: Option<Gpu>) {
        while let Ok(request) = self.requests.try_recv() {
            let reply = match request.ask {
                Ask::Call(name, args, structured_only) => {
                    let env = Env {
                        ctx,
                        gpu: gpu.clone(),
                        headless: false,
                    };
                    editor.mcp_call_with_content(&env, &name, &args, structured_only)
                }
                Ask::Document => Value::String(editor.mcp_document()),
            };
            // The client may have given up waiting.
            let _ = request.reply.send(reply);
        }
        // An accepted quit closes the window when the grace period expires.
        editor.mcp_close_if_due(ctx);
    }
}

/// The HTTP thread's end: forwards each call to the window and waits.
struct Window {
    requests: Sender<Request>,
    ctx: Context,
    reply_timeout: Duration,
}

impl Window {
    fn ask(&self, ask: Ask) -> Result<Value, String> {
        let (reply, answer) = mpsc::channel();
        self.requests
            .send(Request { ask, reply })
            .map_err(|_| "The Logicraft window has closed.".to_owned())?;
        self.ctx.request_repaint();
        answer
            .recv_timeout(self.reply_timeout)
            .map_err(|_| "The Logicraft window did not answer in time.".to_owned())
    }
}

impl Tools for Window {
    fn instructions(&self) -> String {
        format!(
            "{INSTRUCTIONS}\n\nSession: the Logicraft window is open and the person sees every change. Their \
             selection comes with each reply; when they say “this” or “the selected”, use it."
        )
    }

    fn list(&mut self) -> Vec<Value> {
        definitions()
    }

    fn definition(&mut self, name: &str) -> Option<Value> {
        tool_definition(name)
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        self.call_with_metadata(name, args, &Value::Null, None)
    }

    fn call_with_metadata(
        &mut self,
        name: &str,
        args: &Value,
        metadata: &Value,
        _: Option<&ProgressReporter>,
    ) -> Value {
        pause(name, args);
        self.ask(Ask::Call(name.to_owned(), args.clone(), structured_only(metadata)))
            .unwrap_or_else(|error| text_result(error, true))
    }

    fn resources(&self) -> Vec<Value> {
        resources()
    }

    fn read_resource(&mut self, uri: &str) -> Option<Result<Contents, String>> {
        (uri == CIRCUIT_RESOURCE).then(|| {
            self.ask(Ask::Document).map(|document| Contents::Text {
                mime_type: "application/json".into(),
                text: document.as_str().unwrap_or_default().to_owned(),
            })
        })
    }
}

/// Where a window's MCP endpoint listens and what a client must send.
pub struct Endpoint {
    pub url: String,
    pub token: String,
    /// The token was generated for this run instead of read from [`TOKEN_ENV`].
    pub generated: bool,
}

/// Starts the loopback HTTP endpoint of a window. The returned inbox goes to
/// [`Workbench::attach_mcp`].
pub fn serve_window(address: &str, ctx: &Context) -> Result<(Inbox, Endpoint), String> {
    let (token, generated) = match std::env::var(TOKEN_ENV) {
        Ok(token) if !token.trim().is_empty() => {
            let token = token.trim().to_owned();
            if token.len() < MIN_TOKEN_LENGTH || !token.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(format!(
                    "{TOKEN_ENV} must be at least {MIN_TOKEN_LENGTH} printable ASCII characters without spaces"
                ));
            }
            (token, false)
        }
        _ => (random_token()?, true),
    };
    let (inbox, url) = listen(address, ctx, &token, WINDOW_REPLY_TIMEOUT)?;
    Ok((
        inbox,
        Endpoint {
            url,
            token,
            generated,
        },
    ))
}

/// Binds `address` and serves the window behind `ctx` to clients that send
/// `token`. A call fails when the window has not answered in `reply_timeout`.
fn listen(
    address: &str,
    ctx: &Context,
    token: &str,
    reply_timeout: Duration,
) -> Result<(Inbox, String), String> {
    let address: SocketAddr = parse_loopback_addr(address)?;
    let listener = bind_loopback(address).map_err(|error| error.to_string())?;
    let bound = listener.local_addr().map_err(|error| error.to_string())?;
    let (requests, inbox) = mpsc::channel();
    let window = Window {
        requests,
        ctx: ctx.clone(),
        reply_timeout,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let config = HttpConfig::new(token).with_shutdown(Arc::clone(&stop));
    std::thread::Builder::new()
        .name("mcp http".into())
        .spawn(move || {
            if let Err(error) = Server::new(info(), window).serve_http_listener(listener, config) {
                eprintln!("The MCP server stopped: {error}");
            }
        })
        .map_err(|error| error.to_string())?;
    Ok((
        Inbox {
            requests: inbox,
            stop,
        },
        endpoint_url(bound),
    ))
}

fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("Could not generate a bearer token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests;
