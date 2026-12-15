//! Drives `kcl-language-server` over JSON-RPC and checks that it completes attributes of the
//! generated schema. Ignored by default because it needs the server binary (not a crate we can
//! link): build it from the KCL tag pinned in Cargo.toml and run
//!
//! ```text
//! KCL_LANGUAGE_SERVER=/path/to/kcl-language-server cargo test --test lsp_completion -- --ignored
//! ```
//!
//! See docs/kcl-ergonomics.md for the recorded result and the build steps.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

const SCHEMA: &str = include_str!("../fleetr.k");

struct Server {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    next_id: u64,
}

impl Server {
    fn start(bin: &str) -> Server {
        let mut child = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("cannot start {bin}: {e}"));
        let stdin = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            stdin,
            out,
            next_id: 1,
        }
    }

    fn send(&mut self, msg: Value) {
        let body = msg.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn recv(&mut self) -> Value {
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            assert!(self.out.read_line(&mut line).unwrap() > 0, "server closed");
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
        }
        let mut buf = vec![0u8; len];
        self.out.read_exact(&mut buf).unwrap();
        serde_json::from_slice(&buf).unwrap()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let m = self.recv();
            if m.get("method").is_some() {
                // A request from the server (e.g. capability registration): acknowledge it.
                if let Some(rid) = m.get("id") {
                    self.send(json!({"jsonrpc": "2.0", "id": rid, "result": null}));
                }
                continue;
            }
            if m["id"] == json!(id) {
                return m;
            }
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Labels offered at `(line, character)` of `text`, which is saved as `name` in the workspace.
    fn complete(
        &mut self,
        dir: &std::path::Path,
        name: &str,
        text: &str,
        pos: (u32, u32),
    ) -> Vec<String> {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        let uri = format!("file://{}", path.display());
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "kcl", "version": 1, "text": text}}),
        );
        // The server analyses in the background: poll until it answers with something.
        let mut items = vec![];
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(500));
            let r = self.request(
                "textDocument/completion",
                json!({"textDocument": {"uri": uri}, "position": {"line": pos.0, "character": pos.1}}),
            );
            items = match &r["result"] {
                Value::Array(a) => a.clone(),
                Value::Object(_) => r["result"]["items"].as_array().cloned().unwrap_or_default(),
                _ => vec![],
            };
            if !items.is_empty() {
                break;
            }
        }
        let mut labels: Vec<String> = items
            .iter()
            .map(|i| i["label"].as_str().unwrap().to_string())
            .collect();
        labels.sort();
        labels
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
#[ignore = "needs KCL_LANGUAGE_SERVER=<path to kcl-language-server>"]
fn language_server_completes_schema_attributes() {
    let bin = std::env::var("KCL_LANGUAGE_SERVER")
        .expect("set KCL_LANGUAGE_SERVER to the kcl-language-server binary");
    // The layout fleetr-ctl would materialise: a kcl.mod and the schema as package `fleetr`.
    let dir = std::env::temp_dir().join(format!("fleetr-schema-lsp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("fleetr")).unwrap();
    std::fs::write(dir.join("fleetr/fleetr.k"), SCHEMA).unwrap();
    std::fs::write(
        dir.join("kcl.mod"),
        "[package]\nname = \"manifests\"\nedition = \"v0.13.3\"\nversion = \"0.0.1\"\n",
    )
    .unwrap();

    // One server session per probe: in kcl-language-server v0.13.3 a second document opened in
    // the same session got no completions in our runs (quirk recorded in docs/kcl-ergonomics.md).
    let complete = |name: &str, text: &str, pos: (u32, u32)| {
        let mut s = Server::start(&bin);
        let root = format!("file://{}", dir.display());
        let init = s.request(
            "initialize",
            json!({"processId": std::process::id(), "rootUri": root, "capabilities": {},
                   "workspaceFolders": [{"uri": root, "name": "ws"}]}),
        );
        assert!(
            init["result"]["capabilities"]["completionProvider"].is_object(),
            "server must advertise completion: {init}"
        );
        s.notify("initialized", json!({}));
        s.complete(&dir, name, text, pos)
    };

    // Inside `fleetr.Deployment { ... }`: the top-level attributes.
    let top = complete(
        "top.k",
        "import fleetr\n\nd = fleetr.Deployment {\n    \n}\n",
        (3, 4),
    );
    for want in ["metadata", "spec"] {
        assert!(top.iter().any(|l| l == want), "{want} missing from {top:?}");
    }

    // Inside an explicitly typed nested literal: the nested schema's attributes.
    let nested = complete(
        "nested.k",
        "import fleetr\n\nd = fleetr.Deployment {\n    metadata = fleetr.ObjectMeta {name = \"w\"}\n    spec = fleetr.DeploymentSpec {\n        replicas = 1\n        \n    }\n}\n",
        (6, 8),
    );
    for want in ["selector", "template"] {
        assert!(
            nested.iter().any(|l| l == want),
            "{want} missing from {nested:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
