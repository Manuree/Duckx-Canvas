//! Loopback NDJSON client for talking to a running Duckx Canvas desktop window.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use duckx_core::live::{
    LIVE_MAX_LINE_BYTES, LiveInstanceInfo, LiveRequest, LiveResponse, LiveWireRequest,
    list_live_instances, resolve_live_instance,
};
use serde_json::{Value, json};

use crate::CliError;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

/// Sends a single authenticated [`LiveRequest`] to `instance` over loopback TCP NDJSON.
pub fn send_live_request(
    instance: &LiveInstanceInfo,
    request: LiveRequest,
) -> Result<Value, CliError> {
    let sock: SocketAddr = instance
        .addr
        .parse()
        .map_err(|e| CliError::io(format!("Invalid live bridge address `{}`: {e}", instance.addr)))?;
    if !sock.ip().is_loopback() {
        return Err(CliError::sandbox(format!(
            "Refusing to connect to non-loopback live bridge address `{sock}`"
        )));
    }
    let mut stream = TcpStream::connect_timeout(&sock, CONNECT_TIMEOUT).map_err(|e| {
        CliError::io(format!(
            "Failed to connect to Duckx desktop window `{}` ({sock}): {e}",
            instance.instance_id
        ))
    })?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let wire = LiveWireRequest {
        token: instance.token.clone(),
        request,
    };
    let encoded = serde_json::to_string(&wire)
        .map_err(|e| CliError::parse(format!("Failed to serialize live request: {e}")))?;
    stream
        .write_all(encoded.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .and_then(|_| stream.flush())
        .map_err(|e| CliError::io(format!("Failed to send live request: {e}")))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| CliError::io(format!("Failed to read live response: {e}")))?;
    if n == 0 {
        return Err(CliError::io(
            "Duckx desktop window closed the live bridge connection",
        ));
    }
    if line.len() > LIVE_MAX_LINE_BYTES {
        return Err(CliError::io("Live bridge response exceeded max line size"));
    }

    let resp: LiveResponse = serde_json::from_str(line.trim())
        .map_err(|e| CliError::parse(format!("Invalid live bridge response: {e}")))?;
    match resp {
        LiveResponse::Ok { data } => Ok(data),
        LiveResponse::Err { code, message } => match code.as_str() {
            "not_found" => Err(CliError::not_found(message)),
            "usage" => Err(CliError::usage(message)),
            "parse" => Err(CliError::parse(message)),
            "exec" => Err(CliError::exec(message)),
            "lint" => Err(CliError::lint(message)),
            _ => Err(CliError::io(format!("{code}: {message}"))),
        },
    }
}

/// CLI handler for
/// `duckx-cli live <list|ping|context|flush|undo|redo|checkpoint|rollback|list-checkpoints|save> [...] [--target <id|file>] [--text] [--json]`.
pub(crate) fn cmd_live(args: &[String]) -> Result<String, CliError> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    let rest = if args.is_empty() { &[] } else { &args[1..] };

    let mut target: Option<String> = None;
    let mut positional: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut as_json = false;
    let mut as_text = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--target" | "-t" | "--live-target" => {
                i += 1;
                let v = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--target`"))?;
                target = Some(v.clone());
            }
            "--out" | "-o" => {
                i += 1;
                let v = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(v.clone());
            }
            "--text" => as_text = true,
            "--json" => as_json = true,
            "--help" | "-h" => {
                return Ok(crate::subcommand_usage("live")
                    .expect("live usage")
                    .to_string());
            }
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{arg}` for `live`")));
            }
            arg => {
                if positional.is_none() {
                    positional = Some(arg.to_string());
                } else {
                    return Err(CliError::usage(format!(
                        "Unexpected extra argument `{arg}` for `live`"
                    )));
                }
            }
        }
        i += 1;
    }

    let inst_target = || target.as_deref().or(positional.as_deref());

    match sub {
        "list" => {
            let instances = list_live_instances();
            if as_json {
                let sanitized: Vec<Value> = instances
                    .iter()
                    .map(|info| {
                        json!({
                            "version": info.version,
                            "instance_id": info.instance_id,
                            "pid": info.pid,
                            "addr": info.addr,
                            "file_path": info.file_path,
                            "title": info.title,
                            "started_at_ms": info.started_at_ms,
                        })
                    })
                    .collect();
                serde_json::to_string_pretty(&json!({ "instances": sanitized }))
                    .map_err(|e| CliError::parse(e.to_string()))
            } else if instances.is_empty() {
                Ok("No running Duckx Canvas desktop windows found.".to_string())
            } else {
                let mut lines = Vec::new();
                for info in instances {
                    let file = info.file_path.as_deref().unwrap_or("(unsaved)");
                    lines.push(format!(
                        "{}  pid={}  addr={}  title={}  file={}",
                        info.instance_id, info.pid, info.addr, info.title, file
                    ));
                }
                Ok(lines.join("\n"))
            }
        }
        "ping" => {
            let inst = resolve_live_instance(inst_target()).map_err(CliError::not_found)?;
            let data = send_live_request(&inst, LiveRequest::Ping)?;
            if as_json {
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            } else {
                Ok(format!(
                    "pong {} (epoch {})",
                    inst.instance_id,
                    data.get("epoch").and_then(Value::as_u64).unwrap_or(0)
                ))
            }
        }
        "context" => {
            let inst = resolve_live_instance(inst_target()).map_err(CliError::not_found)?;
            if as_text && !as_json {
                let data = send_live_request(
                    &inst,
                    LiveRequest::Inspect {
                        mode: "context".to_string(),
                        ref_selector: None,
                        tree: false,
                        keys: Vec::new(),
                        kind: None,
                        name: None,
                        parent: None,
                        in_rect: None,
                        in_viewport: false,
                        full: false,
                        sockets: false,
                        text: true,
                        width: None,
                        height: None,
                    },
                )?;
                Ok(data
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string())
            } else {
                let data = send_live_request(&inst, LiveRequest::Context)?;
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            }
        }
        "viewport" => {
            let inst = resolve_live_instance(inst_target()).map_err(CliError::not_found)?;
            let data = send_live_request(
                &inst,
                LiveRequest::Inspect {
                    mode: "viewport".to_string(),
                    ref_selector: None,
                    tree: false,
                    keys: Vec::new(),
                    kind: None,
                    name: None,
                    parent: None,
                    in_rect: None,
                    in_viewport: false,
                    full: false,
                    sockets: false,
                    text: as_text && !as_json,
                    width: None,
                    height: None,
                },
            )?;
            if as_text && !as_json {
                Ok(data
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string())
            } else {
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            }
        }
        "flush" => {
            let inst = resolve_live_instance(inst_target()).map_err(CliError::not_found)?;
            let data = send_live_request(&inst, LiveRequest::Flush)?;
            if as_json {
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            } else {
                Ok(format!("flushed playback on {}", inst.instance_id))
            }
        }
        "undo" | "redo" | "list-checkpoints" | "list_checkpoints" => {
            let inst = resolve_live_instance(inst_target()).map_err(CliError::not_found)?;
            let action = if sub == "list-checkpoints" {
                "list_checkpoints"
            } else {
                sub
            };
            let data = send_live_request(
                &inst,
                LiveRequest::Tx {
                    action: action.to_string(),
                    tag: None,
                },
            )?;
            if as_json {
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            } else {
                Ok(format!("{action} on {}: {data}", inst.instance_id))
            }
        }
        "checkpoint" | "rollback" => {
            let tag = positional
                .clone()
                .ok_or_else(|| CliError::usage(format!("Missing <tag> for `live {sub}`")))?;
            let inst = resolve_live_instance(target.as_deref()).map_err(CliError::not_found)?;
            let data = send_live_request(
                &inst,
                LiveRequest::Tx {
                    action: sub.to_string(),
                    tag: Some(tag.clone()),
                },
            )?;
            if as_json {
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            } else {
                Ok(format!("{sub} `{tag}` on {}: {data}", inst.instance_id))
            }
        }
        "save" => {
            let inst = resolve_live_instance(target.as_deref()).map_err(CliError::not_found)?;
            let path = out_path.or(positional);
            let data = send_live_request(&inst, LiveRequest::Save { path })?;
            if as_json {
                serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))
            } else {
                let saved = data
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("(saved)");
                Ok(format!("saved {} to {saved}", inst.instance_id))
            }
        }
        other => Err(CliError::usage(format!(
            "Unknown `live` subcommand `{other}` (expected list, ping, context, flush, undo, redo, checkpoint, rollback, list-checkpoints, save)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::live::LIVE_PROTOCOL_VERSION;
    use std::net::TcpListener;

    #[test]
    fn send_live_request_round_trips_against_mock_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let token = "secret1234567890".to_string();
        let expected_token = token.clone();

        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let wire: LiveWireRequest = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(wire.token, expected_token);
            let resp = LiveResponse::ok(json!({ "ok": true, "epoch": 7 }));
            let out = format!("{}\n", serde_json::to_string(&resp).unwrap());
            stream.write_all(out.as_bytes()).unwrap();
            stream.flush().unwrap();
        });

        let inst = LiveInstanceInfo {
            version: LIVE_PROTOCOL_VERSION,
            instance_id: "mock-1".to_string(),
            pid: std::process::id(),
            addr,
            token,
            file_path: None,
            title: "Mock".to_string(),
            started_at_ms: 0,
        };
        let data = send_live_request(&inst, LiveRequest::Ping).unwrap();
        assert_eq!(data.get("epoch").and_then(Value::as_u64), Some(7));
        handle.join().unwrap();
    }
}
