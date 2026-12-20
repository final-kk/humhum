use crate::{McpToolSpec, server::Mode, tools};
use humhum_api::HumhumClient;
use humhum_schema::{
    composition::RunGenerator,
    query::{ProjectQuery, QueryPage},
    scripting::{ExecuteScript, InspectApi, ScriptMode, StartComposition},
};
use schemars::schema_for;
use serde_json::{Value, json};
use std::{path::Path, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

pub fn composition_tools() -> [McpToolSpec; 2] {
    let mut generator = json!(schema_for!(RunGenerator));
    if let Some(fields) = generator["properties"].as_object_mut() {
        fields.remove("include");
    }
    [
        McpToolSpec {
            name: "start_composition",
            description: "Enable music organization on an ordinary project. Use a separate project to change a chosen model. Intent defaults to context.",
            input_schema: json!(schema_for!(StartComposition)),
        },
        McpToolSpec {
            name: "run_generator",
            description: "Procedural MIDI clip only. Supply a pure TypeScript body returning {key:string,pitch:number,start:number,duration:number,velocity:number,channel?:number}[] in clip-local beats, stable keys and MIDI velocities 1..127. Globals: inputs, parameters, chords, start, duration, seed, random(). Preview before replacing manual notes. Omit code to rerun saved source.",
            input_schema: generator,
        },
    ]
}

fn lifecycle(name: &str) -> bool {
    matches!(
        name,
        "get_workspace" | "new_project" | "open_project" | "save_project" | "close_project"
    )
}

pub fn surface(mode: Mode) -> Vec<McpToolSpec> {
    let mut tools = tools::list_tools();
    if mode == Mode::Script {
        tools.retain(|t| {
            lifecycle(t.name) || matches!(t.name, "run_generator" | "start_composition")
        });
        tools.extend([
            McpToolSpec {
                name: "inspect_api",
                description: "Look up Project, Track, Clip, Bar, music, units, studio or studio.method for the active project. Query composition for the active model and operations.",
                input_schema: json!(schema_for!(InspectApi)),
            },
            McpToolSpec {
                name: "execute_script",
                description: "TypeScript async body. check only type-checks, preview validates without writing, run commits draft changes together. Use print(), project, track(), section(), bar, music, time or await studio.method({...}). Direct studio writes take effect immediately. Keep separate from drafts. No imports, files, network or shared globals. Time in quarter notes, velocities 1..127.",
                input_schema: json!(schema_for!(ExecuteScript)),
            }
        ]);
    }
    tools
}

pub async fn overview(client: &mut HumhumClient) -> Result<Value, String> {
    client
        .query_project(&ProjectQuery::GetProjectOverview(QueryPage {
            limit: Some(1),
            cursor: None,
        }))
        .await
        .map_err(tools::api_message)
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub async fn run(
    client: &mut HumhumClient,
    name: &str,
    input: Value,
    root: Option<&Path>,
) -> Result<Value, String> {
    let (args, preview, check) = match name {
        "execute_script" => {
            let a: ExecuteScript = serde_json::from_value(input).map_err(message)?;
            (
                json!(a),
                a.mode == ScriptMode::Preview,
                a.mode == ScriptMode::Check,
            )
        }
        "inspect_api" => {
            let a: InspectApi = serde_json::from_value(input).map_err(message)?;
            (json!(a), false, true)
        }
        "run_generator" => {
            if input.get("include").is_some() {
                return Err("Provide self-contained generator code".into());
            }
            let a = <RunGenerator as serde::Deserialize>::deserialize(&input).map_err(message)?;
            (input, a.preview.unwrap_or(false), false)
        }
        _ => return Err("unknown script request".into()),
    };
    if name == "inspect_api"
        && args["query"]
            .as_str()
            .is_some_and(|q| q.trim() == "composition")
    {
        return tools::dispatch_tool_detailed(client, "inspect_composition", json!({"limit":1}))
            .await
            .map_err(tools::ToolError::into_message);
    }
    let snapshot = overview(client).await?;
    let version: humhum_schema::ProjectVersion =
        serde_json::from_value(snapshot["version"].clone()).map_err(message)?;
    let mut bound = client
        .clone()
        .with_command_guard(version.into(), String::new());
    if name == "run_generator" && snapshot["composition"]["model"] != "procedural" {
        return Err("Select a procedural project first".into());
    }
    let specs: Vec<_> = tools::common_tools()
        .into_iter()
        .filter(|s| !lifecycle(s.name))
        .collect();
    let root = match root {
        Some(dir) if dir.is_absolute() => dir.to_owned(),
        Some(_) => {
            return Err("--script-runtime requires an absolute agent-readers directory".into());
        }
        None => std::env::current_exe()
            .map_err(message)?
            .with_file_name("agent-readers"),
    };
    let entry = root.join("script/mcp.cjs");
    let node = root.join(if cfg!(windows) { "node.exe" } else { "node" });
    if !entry.is_file() || !node.is_file() {
        return Err("Missing bundled Script runtime. Install agent-readers next to humhum-mcp or set --script-runtime.".into());
    }
    let mut command = Command::new(node);
    command.arg(entry).env_clear();
    // Windows needs SystemRoot for the crypto provider during Node startup.
    #[cfg(windows)]
    command.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").ok_or("Missing SystemRoot")?,
    );
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(message)?;
    let mut writer = child.stdin.take().ok_or("Missing script input")?;
    let mut reader = BufReader::new(child.stdout.take().ok_or("Missing script output")?).lines();
    let mut request = json!({"name":name,"args":args,"snapshot":snapshot,"specs":specs});
    let mut committed = Vec::new();
    let mut published = false;
    loop {
        let mut bytes = serde_json::to_vec(&request).map_err(message)?;
        bytes.push(b'\n');
        writer.write_all(&bytes).await.map_err(message)?;
        let line = reader
            .next_line()
            .await
            .map_err(message)?
            .ok_or("Script runtime exited without a result")?;
        let mut frame: Value = serde_json::from_str(&line).map_err(message)?;
        if let Some(error) = frame["error"].as_str() {
            if committed.is_empty() {
                return Err(error.to_string());
            }
            return Err(format!(
                "{error}. Already committed: {}. Inspect history before retrying.",
                json!(committed)
            ));
        }
        if let Some(result) = frame.get_mut("result") {
            return Ok(result.take());
        }
        let tool = frame["tool"].as_str().ok_or("Invalid script request")?;
        let fields = frame["args"].clone();
        // Only the generator controller can submit a checked realization. The VM
        // itself gets no host methods while evaluating a generator.
        let reply = if tool == "publish_program" && name == "run_generator" && !published {
            published = true;
            crate::edits::publish(
                &mut bound,
                serde_json::from_value(fields).map_err(message)?,
                preview,
            )
            .await
        } else if !specs.iter().any(|s| s.name == tool)
            || check
            || (name == "run_generator"
                && !matches!(
                    tool,
                    "get_project_overview" | "get_track" | "get_clip" | "inspect_composition"
                ))
            || (preview
                && !tools::is_read_only_tool(tool)
                && tool != "render_and_analyze"
                && !(tool == "apply_project_edits" && fields["preview"] == true))
            || (tool == "audition_range" && fields["include_audio"] == true)
        {
            Err(format!("Unavailable in this script mode: {tool}"))
        } else {
            tools::dispatch_tool_detailed(&mut bound, tool, fields)
                .await
                .map_err(tools::ToolError::into_message)
        };
        request = match reply {
            Ok(value) => {
                if let Some(v) = value.get("committed_version").filter(|v| v.is_object()) {
                    committed.push(json!({"tool":tool,"version":v}));
                }
                json!({"result":value})
            }
            Err(err) => json!({"error":err}),
        };
    }
}
