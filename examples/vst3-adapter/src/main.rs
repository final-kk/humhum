use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

const LIST: &str = "instrument.list@1";
const LOAD: &str = "instrument.load@1";
const EDIT: &str = "example.dexed/state.apply_alternate@1";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut output = io::stdout().lock();
    let mut context = Value::Null;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let id = request["id"].clone();
        let params = &request["params"];
        let reply = match request["method"].as_str() {
            Some("initialize") => {
                if std::path::Path::new("stall-initialize").exists() {
                    std::thread::sleep(std::time::Duration::from_secs(12));
                }
                context = params["context"].clone();
                Some(
                    json!({"protocol_version": 1, "adapter_id": "example.dexed", "capabilities": [spec(LIST), spec(LOAD), spec(EDIT)]}),
                )
            }
            Some("instrument.scan@1") => {
                let dir =
                    std::path::Path::new(params["directory"].as_str().ok_or("missing directory")?);
                let mut file = std::fs::File::create_new(dir.join("catalog.jsonl"))?;
                for (key, name) in [
                    ("default", "Dexed Default"),
                    ("bad", "Corrupt test fixture"),
                ] {
                    writeln!(
                        file,
                        "{}",
                        json!({"local_key":key,"name":name,"kind":"instrument","keywords":"synth","locator":key})
                    )?;
                }
                Some(json!({"count":2,"diagnostics":[]}))
            }
            Some("capabilities.describe") if params["capability_id"] == LIST => Some(json!({
                "capability": spec(LIST),
                "input_schema": {"type":"object","additionalProperties":false},
                "output_schema": {"type":"object", "required":["items"], "properties":{
                    "items": {"type":"array","items":{"type":"object","required":["local_key"],"properties":{
                        "local_key":{"type":"string"}, "name":{"type":"string"}, "loadable":{"type":"boolean"}
                    }}}
                }}
            })),
            Some("capabilities.describe") if params["capability_id"] == LOAD => Some(json!({
                "capability": spec(LOAD),
                "input_schema": {"type":"object", "required":["instrument_id"],"properties":{"instrument_id":{"type":"string"}}},
                "output_schema": {"type":"object"}
            })),
            Some("capabilities.describe") if params["capability_id"] == EDIT => Some(json!({
                "capability": spec(EDIT),
                "input_schema": {"type":"object","additionalProperties":false},
                "output_schema": {"type":"object"}
            })),
            Some("capabilities.call") if params["capability_id"] == EDIT => {
                let job_dir = params["job"]["directory"]
                    .as_str()
                    .ok_or("missing job directory")?;
                let previous = params["job"]["input_state_path"]
                    .as_str()
                    .ok_or("missing VST3 input state")?;
                let input = std::fs::read(previous)?;
                let alternate = std::fs::read("alternate.bin")?;
                if input == alternate {
                    return Err("example alternate state is already applied".into());
                }
                std::fs::write(std::path::Path::new(job_dir).join("changed.bin"), alternate)?;
                Some(json!({
                    "result": {"input_state_bytes": input.len()},
                    "prepared_state": {
                        "scope": "job",
                        "class_id": context["installation"]["class_id"],
                        "plugin_version": context["installation"]["version"],
                        "relative_path": "changed.bin"
                    }
                }))
            }
            Some("capabilities.call") if params["capability_id"] == LIST => Some(json!({
                "result": {"items":[
                    {"local_key":"default", "name":"Dexed Default", "loadable":true},
                    {"local_key":"bad", "name":"Corrupt test fixture", "loadable":true}
                ]}
            })),
            Some("capabilities.call") if params["capability_id"] == LOAD => {
                if std::path::Path::new("pause-prepare").exists() {
                    std::fs::write("prepare-entered", [])?;
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
                    while !std::path::Path::new("prepare-resume").exists() {
                        if std::time::Instant::now() >= deadline {
                            return Err("timed out waiting for example driver".into());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                let fixture = match params["arguments"]["instrument_id"].as_str() {
                    Some("default") => Some("default.bin"),
                    Some("bad") => Some("bad.bin"),
                    _ => None,
                };
                fixture.map(|relative_path| {
                    json!({
                        "result": {},
                        "prepared_state": {
                            "class_id": context["installation"]["class_id"],
                            "plugin_version": context["installation"]["version"],
                            "relative_path": relative_path
                        }
                    })
                })
            }
            _ => None,
        };
        let response = if let Some(result) = reply {
            json!({"jsonrpc":"2.0","id":id,"result":result})
        } else {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unknown method or capability"}})
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

fn spec(id: &str) -> Value {
    let (summary, target, effect) = if id == LIST {
        ("List example Dexed instruments", "installation", "read")
    } else if id == LOAD {
        ("Apply a Dexed state file", "track", "project_state")
    } else {
        (
            "Replace the state of an existing Dexed instance",
            "instance",
            "project_state",
        )
    };
    json!({"id":id,"summary":summary,"targets":[target],"effect":effect,"available":true})
}
