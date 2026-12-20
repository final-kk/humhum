use crate::tools::{
    ToolError, dispatch_tool_detailed, is_read_only_tool, read_vocal_audio,
    vocal_audio_spec,
};
use base64::Engine;
use humhum_api::HumhumClient;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Deserialize)]
struct CallToolParams {
    name: String,
    #[serde(default)]
    arguments: Value,
}

pub async fn run_mcp_io<R, W>(reader: R, writer: W, daemon_addr: String) -> std::io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_mcp_io_with_audio(reader, writer, daemon_addr, false, false).await
}

pub async fn run_mcp_io_with_audio<R, W>(
    reader: R,
    writer: W,
    daemon_addr: String,
    allow_vocal_audio: bool,
    allow_project_audio: bool,
) -> std::io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    serve(reader, writer, daemon_addr, allow_vocal_audio, allow_project_audio, Mode::Tools, None).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Mode {
    Script,
    Tools,
}

pub async fn serve<R, W>(
    mut reader: R,
    mut writer: W,
    daemon_addr: String,
    allow_vocal_audio: bool,
    allow_project_audio: bool,
    mode: Mode,
    runtime: Option<std::path::PathBuf>,
) -> std::io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let specs = crate::scripting::surface(mode);
    let mut client: Option<HumhumClient> = None;
    let mut protocol = MCP_PROTOCOL_VERSION;
    let mut line = String::new();

    loop {
        line.clear();
        let bytes = reader.read_line(&mut line).await?;
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                write_json_line(&mut writer, &err_resp).await?;
                continue;
            }
        };

        // Notifications have no id and expect no response.
        if req.id.is_none() {
            continue;
        }
        let id = req.id.unwrap_or(Value::Null);

        let response = match req.method.as_str() {
            "initialize" => {
                protocol = match req.params["protocolVersion"].as_str() {
                    Some("2025-03-26") => "2025-03-26",
                    Some("2025-06-18") => "2025-06-18",
                    Some("2025-11-25") => "2025-11-25",
                    _ => MCP_PROTOCOL_VERSION,
                };
                json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": protocol,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "humhum-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
                })
            }
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => {
                let mut tools = specs.clone();
                if mode == Mode::Tools && allow_vocal_audio && protocol != MCP_PROTOCOL_VERSION {
                    tools.push(vocal_audio_spec());
                }
                json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools }
                })
            }
            "tools/call" => {
                let parsed: Result<CallToolParams, _> = serde_json::from_value(req.params);
                match parsed {
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": format!("Invalid params: {e}") }
                    }),
                    Ok(call) if !specs.iter().any(|t| t.name == call.name)
                        && !(mode == Mode::Tools && call.name == "read_vocal_audio" && allow_vocal_audio && protocol != MCP_PROTOCOL_VERSION) => {
                        json!({"jsonrpc":"2.0","id":id,"result":{"isError":true,"content":[{"type":"text",
                            "text":crate::tools::failure_receipt(&call.name, "unknown tool for this MCP mode").to_string()}]}})
                    }
                    Ok(call) => {
                        if client.is_none() {
                            match HumhumClient::connect(&daemon_addr).await {
                                Ok(c) => client = Some(c),
                                Err(e) => {
                                    let err_result = json!({
                                        "jsonrpc": "2.0",
                                        "id": id,
                                        "result": {
                                            "isError": true,
                                            "content": [{ "type": "text", "text": format!("Failed to connect to humhum-daemon at {daemon_addr}: {e}") }]
                                        }
                                    });
                                    write_json_line(&mut writer, &err_result).await?;
                                    continue;
                                }
                            }
                        }

                        if call.name == "audition_range" && call.arguments["include_audio"].as_bool() == Some(true) {
                            let response = async {
                                if !allow_project_audio { return Err("Enable --allow-project-audio for this client to receive the waveform, or omit include_audio for measurements".to_string()); }
                                if protocol == MCP_PROTOCOL_VERSION { return Err("Request an audio-capable MCP version or omit include_audio".to_string()); }
                                let args = serde_json::from_value(call.arguments).map_err(|e| e.to_string())?;
                                client.as_mut().ok_or("Daemon unavailable")?.audition_range(&args).await.map_err(|e| e.to_string())
                            }.await;
                            let result = match response {
                                Ok((info, wav)) => json!({"content":[{"type":"text","text":info.to_string()},
                                    {"type":"audio","mimeType":"audio/wav","data":base64::engine::general_purpose::STANDARD.encode(wav)}]}),
                                Err(message) => json!({"isError":true,"content":[{"type":"text","text":message}]}),
                            };
                            write_json_line(&mut writer, &json!({"jsonrpc":"2.0","id":id,"result":result})).await?;
                            continue;
                        }
                        if call.name == "read_vocal_audio" {
                            let response = match client.as_mut() {
                                Some(client)
                                    if allow_vocal_audio && protocol != MCP_PROTOCOL_VERSION =>
                                {
                                    read_vocal_audio(client, call.arguments).await
                                }
                                _ => Err("Vocal audio is disabled for this MCP session".into()),
                            };
                            let result = match response {
                                Ok(audio) => json!({"content":[{
                                    "type":"audio", "mimeType":"audio/wav",
                                    "data":base64::engine::general_purpose::STANDARD.encode(audio),
                                }]}),
                                Err(message) => {
                                    json!({"isError":true,"content":[{"type":"text","text":message}]})
                                }
                            };
                            write_json_line(
                                &mut writer,
                                &json!({"jsonrpc":"2.0","id":id,"result":result}),
                            )
                            .await?;
                            continue;
                        }
                        let res_payload: Result<Value, String> = match client.as_mut() {
                            None => Err("daemon client unavailable".to_string()),
                            Some(c) if matches!(call.name.as_str(), "inspect_api" | "execute_script" | "run_generator") => {
                                crate::scripting::run(c, &call.name, call.arguments, runtime.as_deref()).await
                            }
                            Some(c) => {
                                match dispatch_tool_detailed(c, &call.name, call.arguments.clone()).await
                                {
                                    Ok(val) => Ok(val),
                                    Err(ToolError::Message(msg)) => Err(msg),
                                    Err(ToolError::Transport(msg)) => {
                                        client = None;
                                        match HumhumClient::connect(&daemon_addr).await {
                                            Ok(mut fresh) => {
                                                let out = if is_read_only_tool(&call.name) {
                                                    dispatch_tool_detailed(
                                                        &mut fresh,
                                                        &call.name,
                                                        call.arguments,
                                                    )
                                                    .await
                                                    .map_err(|e| match e {
                                                        ToolError::Message(m)
                                                        | ToolError::Transport(m) => m,
                                                    })
                                                } else {
                                                    // Do not blindly replay mutating tools after a transport drop.
                                                    Err(msg)
                                                };
                                                client = Some(fresh);
                                                out
                                            }
                                            Err(_) => Err(msg),
                                        }
                                    }
                                }
                            }
                        };
                        match res_payload {
                            Ok(val) => {
                                json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "isError": false,
                                    "content": [{
                                        "type": "text",
                                        "text": serde_json::to_string_pretty(&val).unwrap_or_default()
                                    }]
                                }
                                })
                            },
                            Err(msg) => json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "isError": true,
                                    "content": [{ "type": "text", "text": crate::tools::failure_receipt(&call.name,&msg).to_string() }]
                                }
                            }),
                        }
                    }
                }
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {other}") }
            }),
        };

        write_json_line(&mut writer, &response).await?;
    }

    Ok(())
}

async fn write_json_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: &Value,
) -> std::io::Result<()> {
    let encoded = serde_json::to_string(value).unwrap_or_default();
    writer.write_all(encoded.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await
}
