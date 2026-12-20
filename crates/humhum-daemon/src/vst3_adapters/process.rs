use super::registry::RegisteredAdapter;
use humhum_schema::Vst3PluginDescriptor;
use humhum_schema::vst3_adapter::{
    ADAPTER_PROTOCOL_VERSION, Vst3AdapterCapability, Vst3AdapterCapabilityDescription,
    Vst3AdapterTarget,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
// Allow sample-library loads to finish and close their helper process before the host reaps it.
const INSTRUMENT_LOAD_TIMEOUT: Duration = Duration::from_secs(360);
const MAX_LINE: usize = 1_048_576;
const MAX_DIAGNOSTIC_BYTES: usize = 8192;

#[derive(Debug, Error)]
pub enum AdapterProcessError {
    #[error("adapter process I/O: {0}")]
    Io(#[from] io::Error),
    #[error("adapter timed out in {0}")]
    Timeout(String),
    #[error("invalid adapter protocol: {0}")]
    Protocol(String),
    #[error("adapter rejected the request ({code}): {message}")]
    Remote { code: i64, message: String },
}

#[derive(Serialize)]
pub struct AdapterContext<'a> {
    pub target: &'a Vst3AdapterTarget,
    pub installation: &'a Vst3PluginDescriptor,
}

#[derive(Debug, Deserialize)]
struct InitializeReply {
    protocol_version: u32,
    adapter_id: String,
    #[serde(default)]
    scan_probe: bool,
    #[serde(default)]
    indexed_list: bool,
    #[serde(default)]
    shared_scan_inventory: bool,
    #[serde(default)]
    parallel_scan: bool,
    capabilities: Vec<Vst3AdapterCapability>,
}

#[derive(Debug, Deserialize)]
pub struct AdapterProcessReply {
    pub result: Value,
    pub prepared_state: Option<PreparedState>,
    pub editor_file_task: Option<EditorFileTask>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorFileTask {
    pub relative_path: String,
    pub receipt_path: String,
}

#[derive(Debug, Serialize)]
pub struct AdapterJob {
    pub directory: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_state_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<Value>,
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactScope {
    #[default]
    Package,
    Job,
}

#[derive(Debug, Deserialize)]
pub struct PreparedState {
    #[serde(default)]
    pub scope: ArtifactScope,
    pub class_id: String,
    pub plugin_version: String,
    #[serde(default)]
    pub relative_path: String,
    #[serde(default)]
    pub format: PreparedStateFormat,
    #[serde(default)]
    pub verify: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PreparedStateFormat {
    #[default]
    Vst3State,
    StartupFile {
        source: PathBuf,
    },
}

#[derive(Deserialize)]
pub(super) struct ScanReceipt {
    pub count: usize,
    pub diagnostics: Vec<String>,
    #[serde(default)]
    pub skipped: usize,
    #[serde(default)]
    pub skip_programs: bool,
    #[serde(default)]
    pub notice: Option<String>,
}

pub struct AdapterProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    diagnostics: JoinHandle<Vec<u8>>,
    next_id: u64,
    pub capabilities: Vec<Vst3AdapterCapability>,
    pub(super) scan_probe: bool,
    pub(super) indexed_list: bool,
    pub(super) shared_scan_inventory: bool,
    pub(super) parallel_scan: bool,
}

impl AdapterProcess {
    pub async fn start(
        package: &RegisteredAdapter,
        context: &AdapterContext<'_>,
    ) -> Result<Self, AdapterProcessError> {
        let mut command = Command::new(&package.entrypoint);
        command
            .current_dir(&package.package_dir)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);

        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("missing adapter stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing adapter stdout"))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("missing adapter stderr"))?;
        let diagnostics = tokio::spawn(async move {
            let mut captured = Vec::new();
            let mut buffer = [0_u8; 1024];
            while let Ok(size @ 1..) = stderr.read(&mut buffer).await {
                let retain = size.min(MAX_DIAGNOSTIC_BYTES.saturating_sub(captured.len()));
                captured.extend_from_slice(&buffer[..retain]);
            }
            captured
        });

        let mut process = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            diagnostics,
            next_id: 1,
            capabilities: Vec::new(),
            scan_probe: false,
            indexed_list: false,
            shared_scan_inventory: false,
            parallel_scan: false,
        };
        let reply: InitializeReply = match process
            .request(
                "initialize",
                json!({
                    "protocol_version": ADAPTER_PROTOCOL_VERSION,
                    "features": ["editor_file_task", "scan_probe", "indexed_list", "shared_scan_inventory", "parallel_scan"],
                    "context": context,
                }),
                HANDSHAKE_TIMEOUT,
            )
            .await
        {
            Ok(reply) => reply,
            Err(error) => {
                process.close().await;
                return Err(error);
            }
        };
        if reply.protocol_version != ADAPTER_PROTOCOL_VERSION
            || reply.adapter_id != package.manifest.id
        {
            process.close().await;
            return Err(AdapterProcessError::Protocol(
                "incompatible protocol version or adapter ID".into(),
            ));
        }
        let mut declared = std::collections::HashSet::new();
        for capability in &reply.capabilities {
            if !declared.insert(&capability.id)
                || !package
                    .manifest
                    .capabilities
                    .provides
                    .contains(&capability.id)
                || capability.targets.is_empty()
                || (!capability.available
                    && capability
                        .unavailable_reason
                        .as_deref()
                        .is_none_or(str::is_empty))
            {
                let error = AdapterProcessError::Protocol(format!(
                    "invalid or undeclared capability '{}'",
                    capability.id
                ));
                process.close().await;
                return Err(error);
            }
        }
        if declared.len() != package.manifest.capabilities.provides.len() {
            process.close().await;
            return Err(AdapterProcessError::Protocol(
                "handshake omitted declared capabilities".into(),
            ));
        }
        process.scan_probe = reply.scan_probe;
        process.indexed_list = reply.indexed_list;
        process.shared_scan_inventory = reply.shared_scan_inventory;
        process.parallel_scan = reply.parallel_scan;
        process.capabilities = reply.capabilities;
        Ok(process)
    }

    pub(super) async fn prepare_inventory(
        &mut self,
        shared: &std::path::Path,
        threads: usize,
    ) -> Result<(), AdapterProcessError> {
        let ready: bool = self
            .request(
                "instrument.prepare_inventory@1",
                json!({"shared_directory":shared, "scan_threads":threads}),
                Duration::from_secs(600),
            )
            .await?;
        if !ready {
            return Err(AdapterProcessError::Protocol(
                "adapter did not prepare its inventory".into(),
            ));
        }
        Ok(())
    }

    fn scan_params(
        &self,
        directory: &std::path::Path,
        shared: &std::path::Path,
        threads: usize,
    ) -> Value {
        let mut params = json!({"directory":directory, "shared_directory":shared});
        if self.shared_scan_inventory || self.parallel_scan {
            params["scan_threads"] = threads.into();
        }
        params
    }

    pub(super) async fn prepare_scan_probe(
        &mut self,
        directory: &std::path::Path,
        shared: &std::path::Path,
        threads: usize,
    ) -> Result<bool, AdapterProcessError> {
        self.request(
            "instrument.scan_probe@1",
            self.scan_params(directory, shared, threads),
            Duration::from_secs(600),
        )
        .await
    }

    pub(super) async fn scan(
        &mut self,
        directory: &std::path::Path,
        shared: &std::path::Path,
        threads: usize,
    ) -> Result<ScanReceipt, AdapterProcessError> {
        self.request(
            "instrument.scan@1",
            self.scan_params(directory, shared, threads),
            Duration::from_secs(600),
        )
        .await
    }

    pub(super) async fn verify(
        &mut self,
        directory: &std::path::Path,
        name: &str,
    ) -> Result<(), AdapterProcessError> {
        let verified: bool = self
            .request(
                "instrument.verify@1",
                json!({"directory":directory,"name":name}),
                REQUEST_TIMEOUT,
            )
            .await?;
        if !verified {
            return Err(AdapterProcessError::Protocol(
                "plugin did not restore the selected sound".into(),
            ));
        }
        Ok(())
    }

    pub async fn describe(
        &mut self,
        capability_id: &str,
    ) -> Result<Vst3AdapterCapabilityDescription, AdapterProcessError> {
        self.request(
            "capabilities.describe",
            json!({"capability_id": capability_id}),
            REQUEST_TIMEOUT,
        )
        .await
    }

    pub async fn call(
        &mut self,
        capability_id: &str,
        arguments: Value,
        job: &AdapterJob,
    ) -> Result<AdapterProcessReply, AdapterProcessError> {
        self.request(
            "capabilities.call",
            json!({
                "capability_id": capability_id,
                "arguments": arguments,
                "job": job,
            }),
            if capability_id == super::dispatch::LOAD_INSTRUMENT {
                INSTRUMENT_LOAD_TIMEOUT
            } else {
                CALL_TIMEOUT
            },
        )
        .await
    }

    async fn request<T: DeserializeOwned>(
        &mut self,
        method: &str,
        params: Value,
        deadline: Duration,
    ) -> Result<T, AdapterProcessError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut outgoing = serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }))
        .map_err(|e| AdapterProcessError::Protocol(e.to_string()))?;
        if outgoing.len() >= MAX_LINE {
            return Err(AdapterProcessError::Protocol(
                "adapter request exceeds maximum line size".into(),
            ));
        }
        outgoing.push(b'\n');
        let wire = timeout(deadline, async {
            self.stdin.write_all(&outgoing).await?;
            self.stdin.flush().await?;
            read_response_line(&mut self.stdout).await
        })
        .await
        .map_err(|_| AdapterProcessError::Timeout(method.into()))??;

        let reply: Value = serde_json::from_slice(&wire)
            .map_err(|e| AdapterProcessError::Protocol(e.to_string()))?;
        if reply.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || reply.get("id").and_then(Value::as_u64) != Some(id)
        {
            return Err(AdapterProcessError::Protocol(
                "incorrect JSON-RPC version or response ID".into(),
            ));
        }
        match (reply.get("result"), reply.get("error")) {
            (Some(result), None) => serde_json::from_value(result.clone())
                .map_err(|e| AdapterProcessError::Protocol(e.to_string())),
            (None, Some(error)) => {
                let code = error.get("code").and_then(Value::as_i64).ok_or_else(|| {
                    AdapterProcessError::Protocol("invalid JSON-RPC error code".into())
                })?;
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        AdapterProcessError::Protocol("missing JSON-RPC error message".into())
                    })?;
                Err(AdapterProcessError::Remote {
                    code,
                    message: message.into(),
                })
            }
            _ => Err(AdapterProcessError::Protocol(
                "expected exactly one result or error".into(),
            )),
        }
    }

    pub async fn close(mut self) {
        let _ = self.child.start_kill();
        let _ = timeout(Duration::from_secs(2), self.child.wait()).await;
        match timeout(Duration::from_millis(150), &mut self.diagnostics).await {
            Ok(Ok(bytes)) if !bytes.is_empty() => {
                tracing::debug!(stderr = %String::from_utf8_lossy(&bytes), "VST3 adapter diagnostic");
            }
            Err(_) => self.diagnostics.abort(),
            _ => {}
        }
    }
}

async fn read_response_line(
    reader: &mut BufReader<ChildStdout>,
) -> Result<Vec<u8>, AdapterProcessError> {
    let mut message = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return Err(AdapterProcessError::Protocol(
                "adapter exited before replying".into(),
            ));
        }
        let newline = chunk.iter().position(|&byte| byte == b'\n');
        let used = newline.map_or(chunk.len(), |index| index + 1);
        if message.len() + used > MAX_LINE {
            return Err(AdapterProcessError::Protocol(
                "adapter response exceeds maximum line size".into(),
            ));
        }
        message.extend_from_slice(&chunk[..used]);
        reader.consume(used);
        if newline.is_some() {
            return Ok(message);
        }
    }
}
