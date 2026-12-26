//! Minimal Language Server Protocol front-end.
//!
//! The server intentionally supports the small surface that matters in an
//! editor: full-document sync, diagnostics, hover for AMXX natives/constants,
//! quick-fix suppressions and formatting. It speaks JSON-RPC over stdio and has
//! no daemon, so `zplint lsp` can be dropped into any LSP client.
//!
//! Framing is the LSP `Content-Length` header; messages are `serde_json`
//! values. Only stdout carries protocol frames - all human output stays off.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use serde_json::{Value, json};

use crate::config::{Config, RulesConfig};

pub fn run(cfg: &Config) -> i32 {
    // Reading happens on its own thread so the loop below can tell whether the editor has sent
    // more changes, and lint only the text the user stopped at.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(std::io::stdin());
        while let Some(body) = read_frame(&mut reader) {
            if tx.send(body).is_err() {
                break;
            }
        }
    });
    serve(&rx, &mut std::io::stdout(), &cfg.rules)
}

/// Handles messages until `exit` or the end of the input, and returns the exit code: 1 when the
/// client left without asking for a `shutdown` first.
fn serve(rx: &Receiver<Vec<u8>>, out: &mut impl Write, rules: &RulesConfig) -> i32 {
    let mut docs: HashMap<String, String> = HashMap::new();
    let mut changed: Vec<String> = Vec::new();
    let mut shutdown = false;

    loop {
        let body = match rx.try_recv() {
            Ok(body) => body,
            Err(TryRecvError::Disconnected) if changed.is_empty() => break,
            Err(_) => {
                // Nothing else is waiting: lint what changed, then sleep until the next message.
                for uri in std::mem::take(&mut changed) {
                    if let Some(text) = docs.get(&uri) {
                        publish(out, rules, &uri, text);
                    }
                }
                match rx.recv() {
                    Ok(body) => body,
                    Err(_) => break,
                }
            }
        };
        let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned();

        match method {
            "initialize" => {
                respond(
                    out,
                    id,
                    json!({
                        "capabilities": {
                            "textDocumentSync": 1,
                            "hoverProvider": true,
                            "codeActionProvider": true,
                            "documentFormattingProvider": true
                        },
                        "serverInfo": { "name": "zplint", "version": env!("CARGO_PKG_VERSION") }
                    }),
                );
            }
            "shutdown" => {
                shutdown = true;
                respond(out, id, Value::Null);
            }
            "exit" => return i32::from(!shutdown),
            "textDocument/didOpen" | "textDocument/didChange" => {
                if let Some((uri, text)) = doc_text(&msg) {
                    docs.insert(uri.clone(), text);
                    if !changed.contains(&uri) {
                        changed.push(uri);
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = doc_uri(&msg)
                    && docs.remove(uri).is_some()
                {
                    // The editor keeps the last diagnostics of a file until it gets new ones.
                    send_diagnostics(out, uri, Vec::new());
                }
            }
            "textDocument/hover" => {
                let result = hover(&msg, &docs);
                respond(out, id, result);
            }
            "textDocument/codeAction" => {
                let result = code_actions(&msg, &docs);
                respond(out, id, result);
            }
            "textDocument/formatting" => {
                let result = formatting(&msg, &docs);
                respond(out, id, result);
            }
            // Unknown notifications and answers to our messages are ignored; an unknown request
            // must be refused, or the client takes `null` for a valid result.
            _ => {
                if let (Some(id), true) = (id, msg.get("method").is_some()) {
                    send(
                        out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": format!("method not found: {method}") }
                        }),
                    );
                }
            }
        }
    }
    0
}

/// The next message body, or `None` at the end of the input.
fn read_frame(reader: &mut impl BufRead) -> Option<Vec<u8>> {
    loop {
        let mut len = 0usize;
        loop {
            let mut line = Vec::new();
            if reader.read_until(b'\n', &mut line).ok()? == 0 {
                return None;
            }
            let line = String::from_utf8_lossy(&line).trim().to_ascii_lowercase();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("content-length:") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        // A frame with no usable length is skipped; dropping the connection would end the session.
        if len == 0 {
            continue;
        }
        if len > 64 * 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).ok()?;
        return Some(buf);
    }
}

fn send(out: &mut impl Write, value: &Value) {
    let body = value.to_string();
    write!(out, "Content-Length: {}\r\n\r\n{}", body.len(), body).ok();
    out.flush().ok();
}

fn respond(out: &mut impl Write, id: Option<Value>, result: Value) {
    let Some(id) = id else { return };
    send(
        out,
        &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    );
}

fn doc_uri(msg: &Value) -> Option<&str> {
    msg.pointer("/params/textDocument/uri")?.as_str()
}

/// The whole text of a `didOpen` or, with full-document sync, of a `didChange`.
fn doc_text(msg: &Value) -> Option<(String, String)> {
    let text = msg.pointer("/params/textDocument/text").or_else(|| {
        msg.pointer("/params/contentChanges")?.as_array()?.last()?.get("text")
    })?;
    Some((doc_uri(msg)?.to_string(), text.as_str()?.to_string()))
}

/// The protocol counts columns in UTF-16 code units, not bytes: `ã` is one column.
fn columns(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

fn publish(out: &mut impl Write, rules: &RulesConfig, uri: &str, text: &str) {
    let path = uri_to_path(uri);
    let issues = crate::engine::lint_source(Path::new(&path), text, rules);
    let lines: Vec<&str> = text.lines().collect();
    let diags = issues
        .into_iter()
        .map(|issue| {
            let line = issue.lineno.saturating_sub(1);
            let end = lines.get(line).map_or(0, |l| columns(l));
            json!({
                "range": { "start": { "line": line, "character": 0 }, "end": { "line": line, "character": end } },
                "severity": if issue.severity == crate::rules::Severity::Error { 1 } else { 2 },
                "code": issue.rule_id,
                "source": "zplint",
                "message": issue.message,
            })
        })
        .collect();
    send_diagnostics(out, uri, diags);
}

fn send_diagnostics(out: &mut impl Write, uri: &str, diagnostics: Vec<Value>) {
    send(
        out,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": { "uri": uri, "diagnostics": diagnostics }
        }),
    );
}

fn hover(msg: &Value, docs: &HashMap<String, String>) -> Value {
    let Some(uri) = msg
        .pointer("/params/textDocument/uri")
        .and_then(Value::as_str)
    else {
        return Value::Null;
    };
    let Some(text) = docs.get(uri) else {
        return Value::Null;
    };
    let Some(word) = word_at(msg, text) else {
        return Value::Null;
    };

    if let Some(f) = crate::api::lookup(&word) {
        let params: Vec<String> = f
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut s = String::new();
                if p.is_array {
                    s.push_str(&format!("arg{}[]", i + 1));
                } else {
                    s.push_str(&format!("arg{}", i + 1));
                }
                if p.optional {
                    s.push_str(" = ...");
                }
                s
            })
            .collect();
        let ret = if f.ret_tag == "_" {
            String::new()
        } else {
            format!("{}:", f.ret_tag)
        };
        let mut md = format!("```pawn\n{}{}({})\n```", ret, f.name, params.join(", "));
        md.push_str(&format!("\n\nAMX Mod X native from `<{}>`.", f.include));
        if let Some(rep) = f.deprecated {
            md.push_str(&format!("\n\n**Deprecated:** {rep}"));
        }
        return json!({ "contents": { "kind": "markdown", "value": md } });
    }
    if let Some((name, value)) = crate::api::CONSTANTS.iter().find(|(n, _)| *n == word) {
        return json!({
            "contents": { "kind": "markdown", "value": format!("```pawn\n#define {} {}\n```", name, value) }
        });
    }
    Value::Null
}

fn code_actions(msg: &Value, docs: &HashMap<String, String>) -> Value {
    let Some(uri) = msg
        .pointer("/params/textDocument/uri")
        .and_then(Value::as_str)
    else {
        return json!([]);
    };
    let Some(text) = docs.get(uri) else {
        return json!([]);
    };
    let Some(diags) = msg
        .pointer("/params/context/diagnostics")
        .and_then(Value::as_array)
    else {
        return json!([]);
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut actions = Vec::new();
    for d in diags {
        let Some(rule) = d.get("code").and_then(Value::as_str) else {
            continue;
        };
        let Some(line) = d.pointer("/range/start/line").and_then(Value::as_u64) else {
            continue;
        };
        let Some(src) = lines.get(line as usize) else {
            continue;
        };
        let end = columns(src);
        actions.push(json!({
            "title": format!("Suppress {rule} with zplint-ignore"),
            "kind": "quickfix",
            "diagnostics": [d],
            "edit": {
                "changes": {
                    uri: [{
                        "range": {
                            "start": { "line": line, "character": end },
                            "end": { "line": line, "character": end }
                        },
                        "newText": format!(" // zplint-ignore {rule}")
                    }]
                }
            }
        }));
    }
    Value::Array(actions)
}

fn formatting(msg: &Value, docs: &HashMap<String, String>) -> Value {
    let Some(uri) = msg
        .pointer("/params/textDocument/uri")
        .and_then(Value::as_str)
    else {
        return Value::Null;
    };
    let Some(text) = docs.get(uri) else {
        return Value::Null;
    };
    let formatted = crate::fmt::format_keeping_eol(text);
    if formatted == *text {
        return json!([]);
    }
    // Replace through the real end of the text. `lines()` hides the final line break, and an edit
    // that stops before it leaves one more blank line on every format.
    let last = text.matches('\n').count() as u64;
    let last_len = columns(text.rsplit('\n').next().unwrap_or_default());
    json!([{
        "range": {
            "start": { "line": 0, "character": 0 },
            "end": { "line": last, "character": last_len }
        },
        "newText": formatted
    }])
}

fn word_at(msg: &Value, text: &str) -> Option<String> {
    let line = msg.pointer("/params/position/line")?.as_u64()? as usize;
    let character = msg.pointer("/params/position/character")?.as_u64()? as usize;
    let src = text.lines().nth(line)?;
    let bytes = src.as_bytes();
    let mut column = 0;
    let character = src
        .char_indices()
        .find(|(_, c)| {
            let here = column >= character;
            column += c.len_utf16();
            here
        })
        .map_or(bytes.len(), |(at, _)| at);
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = character;
    while start > 0 && is_ident(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = character;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    if start == end {
        None
    } else {
        src.get(start..end).map(str::to_string)
    }
}

fn uri_to_path(uri: &str) -> String {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    // Windows file URIs are `file:///C:/...`; Unix paths keep their leading `/`.
    let path = if path.len() > 3 && path.as_bytes()[0] == b'/' && path.as_bytes()[2] == b':' {
        &path[1..]
    } else {
        path
    };
    percent_decode(path)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_and_word_helpers() {
        assert_eq!(
            uri_to_path("file:///C:/cs/plugins/a.sma"),
            "C:/cs/plugins/a.sma"
        );
        assert_eq!(uri_to_path("file:///tmp/a%20b.sma"), "/tmp/a b.sma");
        let text = "client_print(id, print_chat, \"%s\", name)";
        let msg = json!({"params": {"position": {"line": 0, "character": 4}, "textDocument": {"uri": "file:///a.sma"}}});
        assert_eq!(word_at(&msg, text).as_deref(), Some("client_print"));
    }

    const URI: &str = "file:///plugins/a.sma";

    fn message(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "method": method, "params": params })
    }

    fn request(id: u64, method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    fn open(text: &str) -> Value {
        message("textDocument/didOpen", json!({ "textDocument": { "uri": URI, "text": text } }))
    }

    fn change(text: &str) -> Value {
        message("textDocument/didChange", json!({ "textDocument": { "uri": URI }, "contentChanges": [{ "text": text }] }))
    }

    /// Runs a session where every message is already waiting, and returns the answers.
    fn session(messages: &[Value]) -> (Vec<Value>, i32) {
        let (tx, rx) = mpsc::channel();
        for m in messages {
            tx.send(m.to_string().into_bytes()).unwrap();
        }
        drop(tx);
        let mut out = Vec::new();
        let code = serve(&rx, &mut out, &RulesConfig::default());
        let mut reader = BufReader::new(out.as_slice());
        let answers = std::iter::from_fn(|| read_frame(&mut reader))
            .map(|body| serde_json::from_slice(&body).unwrap())
            .collect();
        (answers, code)
    }

    #[test]
    fn a_burst_of_changes_is_linted_once_with_the_last_text() {
        let mut messages = vec![open("public f()\n{\n}\n")];
        messages.extend((0..10).map(|i| change(&format!("public f()\n{{\n\tabort()\n}}\n// {i}\n"))));
        let (answers, _) = session(&messages);
        assert_eq!(answers.len(), 1, "{answers:#?}");
        assert_eq!(answers[0].pointer("/params/diagnostics/0/code"), Some(&json!("abort_call")));
    }

    #[test]
    fn closing_a_file_clears_its_diagnostics() {
        let close = message("textDocument/didClose", json!({ "textDocument": { "uri": URI } }));
        let (answers, _) = session(&[open("public f()\n{\n\tabort()\n}\n"), close]);
        assert_eq!(answers.last().unwrap()["params"], json!({ "uri": URI, "diagnostics": [] }));
    }

    #[test]
    fn columns_are_utf16_units() {
        let text = "public f()\n{\n\tabort() // ação 🎮\n}\n";
        let (answers, _) = session(&[open(text)]);
        assert_eq!(answers[0].pointer("/params/diagnostics/0/range/end/character"), Some(&json!(19)));

        let at = |character| json!({ "params": { "position": { "line": 0, "character": character } } });
        let line = "/* 🎮 é */ client_print(0)";
        assert_eq!(word_at(&at(11), line).as_deref(), Some("client_print"));
        assert_eq!(word_at(&at(23), line).as_deref(), Some("client_print"), "right after the word");
        assert_eq!(word_at(&at(8), line), None);
    }

    /// Applies the edit the way an editor does.
    fn apply_format(text: &str) -> String {
        let (answers, _) = session(&[
            open(text),
            request(1, "textDocument/formatting", json!({ "textDocument": { "uri": URI } })),
        ]);
        let edits = answers.iter().find(|a| a["id"] == 1).unwrap()["result"].as_array().unwrap().clone();
        let Some(edit) = edits.first() else { return text.to_string() };
        let end = |name| edit.pointer(&format!("/range/end/{name}")).unwrap().as_u64().unwrap() as usize;
        let line_start = text.split_inclusive('\n').take(end("line")).map(str::len).sum::<usize>();
        let rest: String = text[line_start..].chars().skip(end("character")).collect();
        format!("{}{rest}", edit["newText"].as_str().unwrap())
    }

    #[test]
    fn formatting_replaces_the_whole_file() {
        let formatted = "public f()\n{\n\treturn 1\n}\n";
        assert_eq!(apply_format("public f()\n{\nreturn 1\n}\n"), formatted);
        assert_eq!(apply_format("public f()\n{\nreturn 1\n}"), formatted);
        assert_eq!(apply_format(formatted), formatted);
        let crlf = formatted.replace('\n', "\r\n");
        assert_eq!(apply_format("public f()\r\n{\r\nreturn 1\r\n}\r\n"), crlf);
        assert_eq!(apply_format(&crlf), crlf);
    }

    #[test]
    fn unknown_requests_are_refused_and_unknown_notifications_ignored() {
        let (answers, _) = session(&[
            message("initialized", json!({})),
            message("workspace/didChangeConfiguration", json!({})),
            json!({ "jsonrpc": "2.0", "id": 9, "result": null }),
            request(7, "textDocument/definition", json!({})),
        ]);
        assert_eq!(answers.len(), 1, "{answers:#?}");
        assert_eq!((&answers[0]["id"], &answers[0]["error"]["code"]), (&json!(7), &json!(-32601)));
    }

    #[test]
    fn exit_code_tells_whether_the_client_shut_down_first() {
        let exit = message("exit", Value::Null);
        assert_eq!(session(std::slice::from_ref(&exit)).1, 1);
        assert_eq!(session(&[request(1, "shutdown", Value::Null), exit]).1, 0);
    }

    #[test]
    fn a_frame_without_a_length_does_not_end_the_session() {
        let input = b"Content-Length: x\r\n\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(read_frame(&mut BufReader::new(&input[..])).as_deref(), Some(&b"{}"[..]));
    }
}
