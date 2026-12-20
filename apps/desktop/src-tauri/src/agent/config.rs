use super::{local, sidecar, write_line};
use humhum_paths::{
    AppPaths, private_directory, read_json, reject_link, require_absolute, write_json,
};
use humhum_schema::{agent_config::*, settings::AppPreferences};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use uuid::Uuid;

use humhum_api::agent_store::{
    Keys, ModelFile, Secret, SettingsFile, StoredAgent, validate_provider,
};
type KeyChanges = BTreeMap<Uuid, String>;
type Store = StoredAgent;
static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn err(e: std::io::Error) -> String {
    e.to_string()
}
fn read_store(root: &Path) -> Result<Store, String> {
    if root.try_exists().map_err(err)? {
        reject_link(root).map_err(err)?;
        let journal = root.join(".pending.json");
        if journal.try_exists().map_err(err)? {
            reject_link(&journal).map_err(err)?;
            let pending: Store = read_json(&journal).map_err(err)?.ok_or("Agent 日志缺失")?;
            pending.validate()?;
            pending.publish(root)?;
            return Store::read(root);
        }
    }
    Store::read(root)
}
trait AgentStore {
    fn commit(&mut self, root: &Path) -> Result<(), String>;
    fn optional(&self, root: &Path, role: Role) -> Result<Option<RuntimeModel>, String>;
    fn publish(&self, root: &Path) -> Result<(), String>;
    fn change(&mut self, settings: AgentConfig, changes: KeyChanges) -> Result<(), String>;
    fn view(self, root: &Path) -> SettingsView;
    fn connection(
        &self,
        root: &Path,
        p: &ProviderConnection,
        key: Option<&str>,
    ) -> Result<Connection, String>;
    fn resolve(
        &self,
        root: &Path,
        role: Role,
        id: Option<&ModelRef>,
        effort: Option<Reasoning>,
    ) -> Result<RuntimeModel, String>;
}
impl AgentStore for Store {
    fn optional(&self, root: &Path, role: Role) -> Result<Option<RuntimeModel>, String> {
        let Some(id) = self.settings.bindings.get(role) else {
            return Ok(None);
        };
        let provider = self.settings.provider(id.provider_id)?;
        if provider.endpoint()?.2 && !self.keys.contains_key(&id.provider_id) {
            return Ok(None);
        }
        self.resolve(root, role, Some(id), None).map(Some)
    }
    fn commit(&mut self, root: &Path) -> Result<(), String> {
        self.validate()?;
        check_script(&self.settings.behavior)?;
        self.settings.revision = self
            .settings
            .revision
            .checked_add(1)
            .ok_or("配置修订溢出")?;
        private_directory(root).map_err(err)?;
        write_json(&root.join(".pending.json"), self).map_err(err)?;
        self.publish(root)
    }
    fn publish(&self, root: &Path) -> Result<(), String> {
        // The journal is removed only once the entire, validated revision is visible.
        let c = &self.settings;
        write_json(&root.join("providers.json"), &c.providers).map_err(err)?;
        write_json(
            &root.join("models.json"),
            &ModelFile {
                models: c.models.clone(),
                inactive_models: c.inactive_models.clone(),
                facts: c.facts.clone(),
            },
        )
        .map_err(err)?;
        write_json(&root.join("bindings.json"), &c.bindings).map_err(err)?;
        write_json(&root.join("credentials.json"), &self.keys).map_err(err)?;
        write_json(
            &root.join("settings.json"),
            &SettingsFile::from_config(root, c),
        )
        .map_err(err)?;
        fs::remove_file(root.join(".pending.json")).map_err(err)
    }
    fn change(&mut self, settings: AgentConfig, changes: KeyChanges) -> Result<(), String> {
        if self.settings.revision != settings.revision {
            return Err("Agent 配置已被其他窗口修改，请重新载入。".into());
        }
        self.keys.retain(|id, key| key.valid_for(&settings, *id));
        for (id, value) in changes {
            if let Some(p) = settings
                .search
                .iter()
                .flat_map(|s| &s.providers)
                .find(|p| p.id == id)
            {
                if p.credential_id.is_some() {
                    return Err("复用凭据时不能另存密钥。".into());
                }
                if value.trim().is_empty() {
                    self.keys.remove(&id);
                } else {
                    self.keys.insert(
                        id,
                        Secret::Search {
                            kind: p.kind,
                            endpoint: p.base_url.clone(),
                            key: value.trim().into(),
                        },
                    );
                }
                continue;
            }
            let p = settings.provider(id)?;
            let (url, style, required) = p.endpoint()?;
            let key = value.trim();
            if key.is_empty() {
                self.keys.remove(&id);
            } else if required {
                self.keys.insert(
                    id,
                    Secret::Model {
                        source: p.source,
                        endpoint: url.into(),
                        style,
                        key: key.into(),
                    },
                );
            } else {
                return Err("此接入不接受 API 密钥。".into());
            }
        }
        self.settings = settings;
        self.validate()
    }
    fn view(self, root: &Path) -> SettingsView {
        let mut credentials = BTreeMap::new();
        for p in &self.settings.providers {
            if p.source == Source::Chatgpt && oauth_dir(root, p.id).join("session.json").is_file() {
                credentials.insert(p.id, "已授权".into());
            } else if let Some(secret) = self.keys.get(&p.id) {
                let suffix = if secret.key().len() > 8 {
                    secret.key().get(secret.key().len() - 4..).unwrap_or("")
                } else {
                    ""
                };
                credentials.insert(p.id, format!("••••{suffix}"));
            }
        }
        for p in self.settings.search.iter().flat_map(|s| &s.providers) {
            if self.keys.contains_key(&p.credential_id.unwrap_or(p.id)) {
                credentials.insert(p.id, "已配置".into());
            }
        }
        SettingsView {
            settings: self.settings,
            credentials,
        }
    }
    fn connection(
        &self,
        root: &Path,
        p: &ProviderConnection,
        key: Option<&str>,
    ) -> Result<Connection, String> {
        validate_provider(p)?;
        let (base_url, provider, requires_key) = p.endpoint()?;
        let api_key = if requires_key {
            Some(
                key.or_else(|| {
                    self.keys
                        .get(&p.id)
                        .filter(|s| s.matches(p))
                        .map(|s| s.key())
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("请填写 {} 的 API Key。", p.name))?
                .to_owned(),
            )
        } else {
            None
        };
        let oauth_directory = (p.source == Source::Chatgpt).then(|| oauth_dir(root, p.id));
        Ok(Connection {
            provider_id: p.id,
            source: p.source,
            base_url: base_url.into(),
            provider,
            api_key,
            oauth_directory,
        })
    }
    fn resolve(
        &self,
        root: &Path,
        role: Role,
        id: Option<&ModelRef>,
        effort: Option<Reasoning>,
    ) -> Result<RuntimeModel, String> {
        let id = id
            .or_else(|| self.settings.bindings.get(role))
            .ok_or("未分配该用途模型。")?;
        let mut model = self.settings.resolve(id, role)?.clone();
        if let Some(source)=&model.price_from {
            model.rates=Some(self.settings.models.iter().find(|m|&m.id==source)
                .and_then(|m|m.rates.clone()).ok_or("估算价格引用已失效")?);
        }
        if let Some(level) = effort {
            model.spec.reasoning = level;
            model.spec.validate()?;
        }
        let connection = self.connection(root, self.settings.provider(id.provider_id)?, None)?;
        Ok(RuntimeModel { model, connection })
    }
}
fn oauth_dir(root: &Path, id: Uuid) -> PathBuf {
    root.join("oauth").join(id.to_string())
}
fn check_script(b: &AgentBehavior) -> Result<(), String> {
    if b.script_enabled {
        let path = Path::new(&b.prompt_script);
        require_absolute(path).map_err(err)?;
        if !path.is_file()
            || !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("js" | "mjs" | "cjs")
            )
        {
            return Err("请选择可读取的 JS 脚本。".into());
        }
    }
    Ok(())
}
fn network(paths: &AppPaths) -> Result<Network, String> {
    let settings = read_json::<AppPreferences>(&paths.data.join("settings.json"))
        .map_err(err)?
        .unwrap_or_default()
        .network;
    #[cfg(windows)]
    if settings.proxy_mode == ProxyMode::System
        && ["HTTPS_PROXY", "HTTP_PROXY"]
            .iter()
            .all(|name| std::env::var_os(name).is_none_or(|v| v.is_empty()))
    {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let key = match user
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        {
            Ok(key) => key,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(settings),
            Err(e) => return Err(err(e)),
        };
        match key.get_value::<u32, _>("ProxyEnable") {
            Ok(1) => {
                let server: String = key.get_value("ProxyServer").map_err(err)?;
                let bypass: String = match key.get_value("ProxyOverride") {
                    Ok(value) => value,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(e) => return Err(err(e)),
                };
                return manual_proxy(settings, &server, &bypass);
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(err(e)),
            _ => {}
        }
    }
    Ok(settings)
}

// All remote model endpoints require HTTPS. Windows may specify a distinct proxy per scheme.
#[cfg(any(windows, test))]
fn manual_proxy(mut network: Network, server: &str, bypass: &str) -> Result<Network, String> {
    let mut socks = None;
    let mut https = None;
    for entry in server.split(';').map(str::trim).filter(|v| !v.is_empty()) {
        match entry.split_once('=') {
            None => https = Some(entry),
            Some((key, v)) if key.eq_ignore_ascii_case("https") => https = Some(v.trim()),
            Some((key, v)) if key.eq_ignore_ascii_case("socks") => socks = Some(v.trim()),
            _ => {}
        }
    }
    let Some(value) = https.or(socks) else {
        return Ok(network);
    };
    let url = if value.contains("://") {
        value.to_owned()
    } else if https.is_some() {
        format!("http://{value}")
    } else {
        format!("socks5://{value}")
    };
    let parsed = tauri::Url::parse(&url).map_err(|_| "系统代理地址无效")?;
    if parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("系统代理地址无效或包含凭据。".into());
    }
    network.proxy_mode = match parsed.scheme() {
        "http" | "https" => ProxyMode::Http,
        "socks5" => ProxyMode::Socks5,
        _ => return Err("系统代理协议不受支持。".into()),
    };
    network.proxy_url = url;
    if !bypass.is_empty() {
        network.no_proxy.push(';');
        network.no_proxy.push_str(bypass);
    }
    Ok(network)
}
fn lock() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    WRITER.lock().map_err(|_| "Agent 配置锁异常".into())
}
fn load(root: &Path) -> Result<Store, String> {
    let _guard = lock()?;
    read_store(root)
}

#[derive(Serialize)]
pub(crate) struct SettingsView {
    settings: AgentConfig,
    credentials: BTreeMap<Uuid, String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    provider_id: Uuid,
    source: Source,
    base_url: String,
    provider: ApiStyle,
    api_key: Option<String>,
    oauth_directory: Option<PathBuf>,
}
#[derive(Serialize)]
pub(super) struct RuntimeModel {
    #[serde(flatten)]
    pub model: EnabledModel,
    #[serde(flatten)]
    connection: Connection,
}

#[derive(Serialize,Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentSettings {
    pub search: Option<SearchSettings>,
    pub search_keys: BTreeMap<Uuid, String>,
    #[serde(flatten)]
    pub network: Network,
    pub chat: Option<RuntimeModel>,
    pub native_listen: bool,
    pub listen: Option<RuntimeModel>,
    #[serde(skip)]
    pub speech: Option<RuntimeModel>,
    #[serde(skip)]
    pub music: Option<RuntimeModel>,
    #[serde(skip)]
    pub decision: Option<RuntimeModel>,
    #[serde(skip)]
    pub live_media: bool,
    pub prompt_script: String,
}
impl AgentSettings {
    pub(super) fn listen_target(&self) -> Option<&RuntimeModel> {
        if self.native_listen { self.chat.as_ref() } else { self.listen.as_ref() }
    }

    pub(super) fn check_persistent(&self) -> Result<(), String> {
        let facts: Facts = serde_json::from_str(include_str!("../../../agent/models.json"))
            .map_err(|e| e.to_string())?;
        if self.chat.as_ref().is_some_and(|chat| {
            chat.connection.source == Source::Openai
                && chat.model.spec.protocol == Protocol::Responses
                && facts.facts.iter().any(|fact| {
                    fact.persistent_reasoning && fact.slug == chat.model.id.slug
                        && fact.spec.protocol == chat.model.spec.protocol
                })
        }) {
            return Ok(());
        }
        Err("当前模型或接入不支持持续模式。".into())
    }

    // Freeze both credentials and advertised abilities for the entire response, including scripts.
    pub fn refresh_media(&mut self, root: &Path) -> Result<Value, String> {
        if !self.live_media { return Err("当前运行不支持动态配置。".into()); }
        let store = load(root)?;
        let music = store.optional(root, Role::Music)?;
        let decision = store.optional(root, Role::Decision)?;
        (self.music, self.decision) = (music, decision);
        let mut specs = Value::Array(super::tools::media_specs().into());
        self.filter_tools(&mut specs);
        Ok(specs)
    }
    pub fn tools(&self) -> Value {
        let mut tools = super::tools::specs();
        self.filter_tools(&mut tools);
        tools
    }
    fn filter_tools(&self, tools:&mut Value) {
        if let Some(array) = tools.as_array_mut() {
            array.retain(|t| match t["name"].as_str() {
                Some("synthesize_speech") => self.speech.is_some(),
                Some("judge_audio") => self.decision.is_some(),
                Some("generate_music_clip") => self.music.is_some(),
                Some("listen") => self.listen_target().is_some(),
                _ => true,
            });
            if let Some(entry) = &self.music
                && let Some(tool) = array.iter_mut().find(|t| t["name"] == "generate_music_clip")
            {
                let capabilities = &entry.model.spec.music;
                let description = format!("{} Active model {}. Capabilities (absent = text only): {}",
                    tool["description"].as_str().unwrap_or_default(),entry.model.id.slug,json!(capabilities));
                tool["description"] = json!(description);
            }
        }
    }
}
pub(super) fn run_settings(
    app: &AppHandle,
    id: Option<&ModelRef>,
    reasoning: Option<Reasoning>,
) -> Result<AgentSettings, String> {
    let mut settings = run_settings_at(local::app_paths(app),id,reasoning)?;
    settings.live_media = true;
    Ok(settings)
}
pub(super) fn run_settings_at(paths:humhum_paths::AppPaths,id:Option<&ModelRef>,reasoning:Option<Reasoning>)->Result<AgentSettings,String>{
    let root = paths.agent();
    let store = load(&root)?;
    let b = &store.settings.behavior;
    check_script(b)?;
    if store.settings.bindings.chat.is_none() {
        return Err("请先分配主推理模型。".into());
    }
    let chat = store.resolve(&root, Role::Chat, id, reasoning)?;
    // Bind the recipient once so approval and delivery use the same connection, including chat overrides.
    let native_listen = b.prefer_native_audio && chat.model.spec.supports(Role::Listen, chat.connection.source);
    let mut search_keys = BTreeMap::new();
    for p in store
        .settings
        .search
        .iter()
        .filter(|s| s.external)
        .flat_map(|s| &s.providers)
        .filter(|p| p.search || p.fetch)
    {
        if let Some(key) = store.keys.get(&p.credential_id.unwrap_or(p.id)) {
            search_keys.insert(p.id, key.key().to_owned());
        }
    }
    Ok(AgentSettings {
        search: store.settings.search.clone(),
        search_keys,
        network: network(&paths)?,
        chat: Some(chat),
        native_listen,
        listen: if native_listen { None } else { store.optional(&root, Role::Listen)? },
        speech: store.optional(&root, Role::Speech)?,
        music: store.optional(&root, Role::Music)?,
        decision: store.optional(&root, Role::Decision)?,
        live_media: false,
        prompt_script: if b.script_enabled {
            b.prompt_script.clone()
        } else {
            String::new()
        },
    })
}
pub(super) fn music_settings(
    app: &AppHandle,
    id: &ModelRef,
) -> Result<(Network, RuntimeModel), String> {
    let paths = local::app_paths(app);
    let root = paths.agent();
    let store = load(&root)?;
    if store.settings.bindings.music.is_none() {
        return Err("请先为工程音乐生成分配模型。".into());
    }
    Ok((
        network(&paths)?,
        store.resolve(&root, Role::Music, Some(id), None)?,
    ))
}

#[tauri::command]
pub(crate) fn agent_settings(app: AppHandle) -> Result<SettingsView, String> {
    let root = local::app_paths(&app).agent();
    Ok(load(&root)?.view(&root))
}

fn notify(app: &AppHandle, store: Store, root: &Path) -> SettingsView {
    let view = store.view(root);
    let _ = app.emit("humhum://agent-settings-updated", &view);
    view
}

#[tauri::command]
pub(crate) fn agent_update_settings(
    app: AppHandle,
    settings: AgentConfig,
    keys: KeyChanges,
) -> Result<SettingsView, String> {
    let root = local::app_paths(&app).agent();
    let _guard = lock()?;
    let mut store = read_store(&root)?;
    store.change(settings, keys)?;
    store.commit(&root)?;
    Ok(notify(&app, store, &root))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    settings: AgentConfig,
    credentials: Option<Keys>,
    script: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportPreview {
    settings: AgentConfig,
    conflicts: Vec<String>,
    credential_count: usize,
    has_script: bool,
    digest: String,
}

#[tauri::command]
pub(crate) fn export_agent_config(
    app: AppHandle,
    path: PathBuf,
    credentials: bool,
    script: bool,
) -> Result<(), String> {
    require_absolute(&path).map_err(err)?;
    let root = local::app_paths(&app).agent();
    let mut store = load(&root)?;
    let b = &mut store.settings.behavior;
    let source = if script && !b.prompt_script.is_empty() {
        Some(fs::read_to_string(&b.prompt_script).map_err(err)?)
    } else {
        None
    };
    b.script_enabled = false;
    b.prompt_script.clear();
    let package = Package {
        settings: store.settings,
        credentials: credentials.then_some(store.keys),
        script: source,
    };
    write_json(&path, &package).map_err(err)
}
#[tauri::command]
pub(crate) fn import_agent_config(
    app: AppHandle,
    path: PathBuf,
    revision: u64,
    confirm: Option<String>,
) -> Result<ImportPreview, String> {
    use sha2::{Digest, Sha256};
    require_absolute(&path).map_err(err)?;
    let bytes = fs::read(path).map_err(err)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let mut package: Package = serde_json::from_slice(&bytes)
        .map_err(|e| format!("导入文件结构无效，行 {}，列 {}", e.line(), e.column()))?;
    let root = local::app_paths(&app).agent();
    let _guard = lock()?;
    let current = read_store(&root)?;
    if current.settings.revision != revision {
        return Err("配置已改变，请重新预览。".into());
    }
    package.settings.revision = revision;
    package.settings.behavior.script_enabled = false;
    package.settings.behavior.prompt_script.clear();
    let conflicts = package
        .settings
        .providers
        .iter()
        .filter(|p| current.settings.provider(p.id).is_ok())
        .map(|p| p.name.clone())
        .collect();
    let mut store = Store {
        settings: package.settings,
        keys: package.credentials.unwrap_or_default(),
    };
    store.validate()?;
    let preview = ImportPreview {
        settings: store.settings.clone(),
        credential_count: store.keys.len(),
        conflicts,
        has_script: package.script.is_some(),
        digest,
    };
    if let Some(confirmed) = confirm {
        if confirmed != preview.digest {
            return Err("文件已改变，请重新预览。".into());
        }
        if let Some(source) = package.script {
            private_directory(&root).map_err(err)?;
            let dir = root.join("scripts");
            fs::create_dir_all(&dir).map_err(err)?;
            reject_link(&dir).map_err(err)?;
            let file = dir.join(format!("{}.js", Uuid::new_v4()));
            humhum_paths::write_bytes(&file, source.as_bytes()).map_err(err)?;
            store.settings.behavior.prompt_script = file.to_string_lossy().into_owned();
        }
        store.commit(&root)?;
        notify(&app, store, &root);
    }
    Ok(preview)
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Capabilities,
    SearchTest,
    FetchTest,
    Catalog,
    Cached,
    Login,
    Logout,
    Usage,
    Test,
    Script,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    action: Action,
    search: Option<SearchProvider>,
    provider: Option<ProviderConnection>,
    key: Option<String>,
    model: Option<EnabledModel>,
    role: Option<Role>,
    script: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CatalogItem {
    slug: String,
    label: String,
    max_input: Option<u32>,
    max_output: Option<u32>,
    context_window: Option<u32>,
    efforts: Option<Vec<String>>,
    images: Option<bool>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Capabilities {
    connection_verified: bool,
    images: bool,
    native_search: Option<ApiStyle>,
    url_context: Option<bool>,
    search_unavailable: Option<bool>,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ManageStatus {
    Cached,
    Search { count: u64, ms: u64 },
    Fetch { bytes: u64, ms: u64 },
    Script,
    Usage,
    Login,
    NoSession,
    SignedOut,
    LocalOnly,
    Catalog,
    Capabilities,
    Chat { image_failed: bool },
    Listen { text: String },
    Decision { answer: String },
    Audio,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ResultInfo {
    capabilities: Option<Capabilities>,
    status: ManageStatus,
    models: Option<Vec<CatalogItem>>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Directory {
    source: Source,
    endpoint: String,
    style: ApiStyle,
    models: Vec<CatalogItem>,
}

#[tauri::command]
pub(crate) async fn agent_draft(app: AppHandle, draft: Draft) -> Result<ResultInfo, String> {
    let paths = local::app_paths(&app);
    let root = paths.agent();
    let store = load(&root)?;
    let network = network(&paths)?;
    let mut payload = json!({"kind":"manage","action":draft.action,"network":network});
    let mut cache = None;
    let mut provider_info = None;
    let mut temp = None;
    if matches!(draft.action, Action::SearchTest | Action::FetchTest) {
        let p = draft.search.ok_or("请选择搜索接入。")?;
        let mut check = Store::default();
        check.settings.providers = store.settings.providers.clone();
        check.settings.search = Some(SearchSettings {
            native: false,
            external: true,
            default_search: None,
            default_fetch: None,
            providers: vec![p.clone()],
        });
        check.validate()?;
        let key = if let Some(id) = p.credential_id {
            Some(store.keys.get(&id).ok_or("DeepSeek 接入缺少凭据。")?.key())
        } else {
            draft.key.as_deref().or_else(|| {
                store
                    .keys
                    .get(&p.id)
                    .filter(|k| k.matches_search(&p))
                    .map(Secret::key)
            })
        };
        payload["provider"] = json!(p);
        payload["key"] = json!(key);
    } else if draft.action == Action::Script {
        let script = draft.script.ok_or("未选择脚本")?;
        check_script(&AgentBehavior {
            script_enabled: true,
            prompt_script: script.clone(),
            ..Default::default()
        })?;
        payload["script"] = json!(script);
    } else {
        let provider = draft.provider.ok_or("请选择接入来源。")?;
        validate_provider(&provider)?;
        let (url, style, _) = provider.endpoint()?;
        let file = paths
            .cache()
            .join("models")
            .join(format!("{}.json", provider.id));
        if draft.action == Action::Cached {
            let catalog: Option<Directory> = read_json(&file).map_err(err)?;
            return Ok(ResultInfo {
                capabilities: None,
                status: ManageStatus::Cached,
                models: catalog
                    .filter(|c| {
                        c.source == provider.source && c.endpoint == url && c.style == style
                    })
                    .map(|c| c.models),
            });
        }
        if matches!(draft.action, Action::Login | Action::Logout | Action::Usage)
            && provider.source != Source::Chatgpt
        {
            return Err("该来源不使用订阅授权。".into());
        }
        if provider.source == Source::Chatgpt {
            private_directory(&root).map_err(err)?;
            for dir in [root.join("oauth"), oauth_dir(&root, provider.id)] {
                fs::create_dir_all(&dir).map_err(err)?;
                reject_link(&dir).map_err(err)?;
            }
        }
        let connection = store.connection(&root, &provider, draft.key.as_deref())?;
        provider_info = Some((provider.source, url.to_owned(), style));
        cache = Some(file);
        if matches!(draft.action, Action::Test | Action::Capabilities) {
            let model = draft.model.ok_or("请选择测试模型。")?;
            let role = draft.role.ok_or("请选择测试用途。")?;
            let config = AgentConfig {
                providers: vec![provider],
                models: vec![model.clone()],
                ..Default::default()
            };
            config.validate()?;
            config.resolve(&model.id, role)?;
            payload["model"] = json!(RuntimeModel { model, connection });
            payload["role"] = json!(role);
            payload["capabilityDirectory"] = json!(paths.cache().join("models"));
            if draft.action == Action::Test {
                fs::create_dir_all(paths.temp()).map_err(err)?;
                let directory = tempfile::tempdir_in(paths.temp()).map_err(err)?;
                payload["output"] = json!(directory.path().join("test-audio"));
                temp = Some(directory);
            }
        } else {
            payload["connection"] = json!(connection);
        }
    }
    let mut process = sidecar()?;
    #[cfg(windows)]
    process.creation_flags(0x0800_0000);
    let mut child = process
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(err)?;
    write_line(
        &mut child.stdin.take().ok_or("无法建立 Agent 输入")?,
        payload,
    )
    .await?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("无法读取 Agent 结果")?).lines();
    let line = tokio::time::timeout(std::time::Duration::from_secs(365), lines.next_line())
        .await
        .map_err(|_| "Agent 请求超时")?
        .map_err(err)?
        .ok_or("Agent 未返回结果")?;
    let reply: Value = serde_json::from_str(&line).map_err(|_| "Agent 返回了无效数据")?;
    let event = &reply["event"];
    if event["kind"] != "managed" {
        return Err(event["message"].as_str().unwrap_or("Agent 操作失败").into());
    }
    let mut info: ResultInfo =
        serde_json::from_value(event["result"].clone()).map_err(|_| "Agent 返回了无效结果")?;
    if let (Some(path), Some((source, endpoint, style))) = (cache, provider_info) {
        match draft.action {
            Action::Catalog => {
                let models = info.models.take().ok_or("接入未返回目录")?;
                let directory = Directory {
                    source,
                    endpoint,
                    style,
                    models,
                };
                write_json(&path, &directory).map_err(err)?;
                info.models = Some(directory.models);
            }
            Action::Logout | Action::Login if path.try_exists().map_err(err)? => {
                fs::remove_file(path).map_err(err)?;
            }
            _ => {}
        }
    }
    drop(temp);
    Ok(info)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Facts {
    schema: u32,
    facts: Vec<ModelFact>,
}
#[tauri::command]
pub(crate) fn model_facts(
    path: PathBuf,
    export_facts: Option<Vec<ModelFact>>,
) -> Result<Vec<ModelFact>, String> {
    require_absolute(&path).map_err(err)?;
    let mut bundled: Facts = serde_json::from_str(include_str!("../../../agent/models.json"))
        .map_err(|e| e.to_string())?;
    if let Some(mut facts) = export_facts {
        bundled.facts.retain(|f| {
            !facts.iter().any(|custom| {
                custom.slug == f.slug && custom.spec.protocol.style() == f.spec.protocol.style()
            })
        });
        facts.append(&mut bundled.facts);
        bundled.facts = facts;
        write_json(&path, &bundled).map_err(err)?;
        return Ok(vec![]);
    }
    let data: Facts = read_json(&path).map_err(err)?.ok_or("规格文件不存在。")?;
    if data.schema != bundled.schema {
        return Err("模型规格格式不正确。".into());
    }
    let config = AgentConfig {
        facts: data.facts,
        ..Default::default()
    };
    config.validate()?;
    Ok(config.facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_scripts_move_with_agent_and_reject_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agent");
        let local = root.join("scripts/test.js");
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(&local, "// fixture").unwrap();
        let mut store = Store::default();
        store.settings.behavior.prompt_script = local.display().to_string();
        store.commit(&root).unwrap();
        let moved = dir.path().join("new");
        fs::rename(root, &moved).unwrap();
        let loaded = read_store(&moved).unwrap();
        assert_eq!(
            Path::new(&loaded.settings.behavior.prompt_script),
            moved.join("scripts/test.js")
        );
        assert!(!loaded.settings.behavior.script_enabled);
        let mut bad = SettingsFile::from_config(&moved, &loaded.settings);
        bad.behavior.prompt_script = "scripts/../escape.js".into();
        write_json(&moved.join("settings.json"), &bad).unwrap();
        assert!(read_store(&moved).is_err());
    }

    #[test]
    fn search_keys_bind_to_endpoint_and_borrow_only_official_deepseek() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agent");
        let mut store = Store::default();
        let mut config = store.settings.clone();
        let owner = Uuid::new_v4();
        config.providers.push(ProviderConnection {
            id: owner,
            name: "model".into(),
            source: Source::Deepseek,
            custom: None,
        });
        let p = SearchProvider {
            id: Uuid::new_v4(),
            name: "web".into(),
            kind: SearchKind::Deepseek,
            base_url: "https://api.deepseek.com".into(),
            credential_id: Some(owner),
            search: true,
            fetch: true,
            timeout_ms: 5000,
            concurrency: 2,
        };
        let other = SearchProvider {
            id: Uuid::new_v4(),
            name: "second".into(),
            credential_id: None,
            ..p.clone()
        };
        config.search = Some(SearchSettings {
            native: true,
            external: true,
            providers: vec![p.clone(), other.clone()],
            default_search: Some(p.id),
            default_fetch: Some(other.id),
        });
        store
            .change(
                config,
                BTreeMap::from([
                    (owner, "model-only".into()),
                    (other.id, "search-only".into()),
                ]),
            )
            .unwrap();
        store.commit(&root).unwrap();
        let mut loaded = read_store(&root).unwrap();
        assert_eq!(loaded.keys.len(), 2);
        assert!(!loaded.keys.contains_key(&p.id));
        let view = serde_json::to_string(&read_store(&root).unwrap().view(&root)).unwrap();
        assert!(!view.contains("model-only") && !view.contains("search-only"));
        let mut changed = loaded.settings.clone();
        changed.search.as_mut().unwrap().providers[1].base_url = "https://other.example".into();
        loaded.change(changed.clone(), KeyChanges::new()).unwrap();
        assert!(!loaded.keys.contains_key(&other.id));
        changed.search.as_mut().unwrap().providers[0].base_url = "https://other.example".into();
        assert!(changed.validate().is_err());
        changed.search.as_mut().unwrap().providers[0] = p;
        changed.providers.clear();
        assert!(changed.validate().is_err());
    }

    #[test]
    fn windows_system_proxy_selects_https_and_retains_bypass() {
        let network = manual_proxy(
            Network::default(),
            "http=one:81;https=secure:82;socks=three:83",
            "<local>;*.example.com",
        )
        .unwrap();
        assert_eq!(network.proxy_url, "http://secure:82");
        assert!(network.no_proxy.contains("*.example.com"));
        assert_eq!(
            manual_proxy(Network::default(), "socks=three:83", "")
                .unwrap()
                .proxy_mode,
            ProxyMode::Socks5
        );
        assert!(manual_proxy(Network::default(), "http://user:pass@host", "").is_err());
    }

    #[test]
    fn journal_recovers_and_endpoint_changes_forget_only_their_own_secret() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agent");
        let mut store = read_store(&root).unwrap();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let mut settings = store.settings.clone();
        for id in [a, b] {
            settings.providers.push(ProviderConnection {
                id,
                name: id.to_string(),
                source: Source::Custom,
                custom: Some(CustomEndpoint {
                    base_url: "https://example.test/v1".into(),
                    api_style: ApiStyle::Openai,
                    requires_key: true,
                }),
            });
        }
        store
            .change(
                settings.clone(),
                BTreeMap::from([(a, "alpha-secret".into()), (b, "beta-secret".into())]),
            )
            .unwrap();
        store.commit(&root).unwrap();
        assert!(
            !serde_json::to_string(&read_store(&root).unwrap().view(&root))
                .unwrap()
                .contains("alpha-secret")
        );
        assert!(store.change(settings, KeyChanges::new()).is_err());
        let mut changed = store.settings.clone();
        changed.providers[0].custom.as_mut().unwrap().base_url = "https://other.test/v1".into();
        store.change(changed, KeyChanges::new()).unwrap();
        assert_eq!(store.keys.len(), 1);
        assert!(store.keys.contains_key(&b));
        write_json(&root.join(".pending.json"), &store).unwrap();
        fs::write(root.join("providers.json"), "broken").unwrap();
        assert_eq!(read_store(&root).unwrap().settings, store.settings);
        assert!(!root.join(".pending.json").exists());
        fs::write(
            root.join("settings.json"),
            r#"{"revision":1,"behavior":{},"extra":true}"#,
        )
        .unwrap();
        assert!(read_store(&root).is_err());
    }

    #[test]
    fn deepseek_only_resolves_active_text_models_on_its_own_protocol() {
        let facts: Facts =
            serde_json::from_str(include_str!("../../../agent/models.json")).unwrap();
        let fact = facts
            .facts
            .into_iter()
            .find(|f| f.slug == "deepseek-flash")
            .unwrap();
        let provider = ProviderConnection {
            id: Uuid::new_v4(),
            name: "DeepSeek".into(),
            source: Source::Deepseek,
            custom: None,
        };
        assert_eq!(
            provider.endpoint().unwrap(),
            ("https://api.deepseek.com", ApiStyle::Deepseek, true)
        );
        let id = ModelRef {
            provider_id: provider.id,
            slug: fact.slug,
        };
        let model = EnabledModel {
            id: id.clone(),
            label: fact.label,
            spec: fact.spec,
            rates: None,
            price_from: None,
        };
        let mut config = AgentConfig {
            providers: vec![provider],
            models: vec![model],
            ..Default::default()
        };
        config.validate().unwrap();
        config.resolve(&id, Role::Chat).unwrap();
        for role in [Role::Listen, Role::Speech, Role::Music, Role::Decision] {
            assert!(config.resolve(&id, role).is_err());
        }
        config.inactive_models = Some(config.models.clone());
        assert!(config.validate().is_err());
        config.models.clear();
        config.validate().unwrap();
        assert!(config.resolve(&id, Role::Chat).is_err());
        config.providers[0].source = Source::Anthropic;
        assert!(config.validate().is_err());
    }

    #[test]
    fn specs_validate_and_optional_missing_key_does_not_block_chat() {
        let facts: Facts =
            serde_json::from_str(include_str!("../../../agent/models.json")).unwrap();
        let mut store = Store::default();
        store.settings.facts = facts.facts;
        store.validate().unwrap();
        let fact = store
            .settings
            .facts
            .iter()
            .find(|f| f.spec.supports(Role::Listen, Source::Openai))
            .unwrap()
            .clone();
        let id = ModelRef {
            provider_id: Uuid::new_v4(),
            slug: fact.slug,
        };
        store.settings.providers.push(ProviderConnection {
            id: id.provider_id,
            name: "API".into(),
            source: Source::Openai,
            custom: None,
        });
        store.settings.models.push(EnabledModel {
            id: id.clone(),
            label: fact.label,
            spec: fact.spec,
            rates: None,
            price_from: None,
        });
        store.settings.bindings.listen = Some(id);
        store.validate().unwrap();
        assert!(
            store
                .optional(Path::new("."), Role::Listen)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn native_listening_follows_the_active_chat_connection_and_saved_preference() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::locate(dir.path(), dir.path(), Some(dir.path())).unwrap();
        let preferences = AppPreferences {
            network: Network { proxy_mode: ProxyMode::Direct, ..Default::default() },
            ..Default::default()
        };
        write_json(&paths.data.join("settings.json"), &preferences).unwrap();
        let facts: Facts = serde_json::from_str(include_str!("../../../agent/models.json")).unwrap();
        let fact = facts.facts.into_iter().find(|f| {
            f.spec.protocol == Protocol::Responses && f.spec.supports(Role::Listen, Source::Openai)
        }).unwrap();
        let api = ModelRef { provider_id: Uuid::new_v4(), slug: fact.slug.clone() };
        let subscription = ModelRef { provider_id: Uuid::new_v4(), slug: fact.slug };
        let mut store = Store::default();
        let mut config = AgentConfig::default();
        assert!(config.behavior.prefer_native_audio);
        for (id, source) in [(&api, Source::Openai), (&subscription, Source::Chatgpt)] {
            config.providers.push(ProviderConnection {
                id: id.provider_id, name: id.provider_id.to_string(), source, custom: None,
            });
            let mut spec = fact.spec.clone();
            spec.audio_input = source == Source::Openai;
            config.models.push(EnabledModel {
                id: id.clone(), label: fact.label.clone(), spec, rates: None, price_from: None,
            });
        }
        config.bindings.chat = Some(api.clone());
        store.change(config, BTreeMap::from([(api.provider_id, "test-api".into())])).unwrap();
        store.commit(&paths.agent()).unwrap();
        let run = |id: Option<&ModelRef>| run_settings_at(paths.clone(), id, None).unwrap();
        let exposes_listen = |settings: &AgentSettings| {
            settings.tools().as_array().unwrap().iter().any(|tool| tool["name"] == "listen")
        };

        let native = run(None);
        assert!(exposes_listen(&native));
        assert_eq!(native.listen_target().unwrap().model.id, api);
        let wire = serde_json::to_value(native).unwrap();
        assert_eq!(wire["nativeListen"], true);
        assert_eq!(wire["listen"], Value::Null);
        assert!(!exposes_listen(&run(Some(&subscription))));

        store.settings.bindings.listen = Some(api.clone());
        store.commit(&paths.agent()).unwrap();
        let same = run(None);
        assert!(same.native_listen && same.listen.is_none());
        let fallback = run(Some(&subscription));
        assert!(!fallback.native_listen && exposes_listen(&fallback));
        assert_eq!(fallback.listen_target().unwrap().model.id, api);

        store.settings.behavior.prefer_native_audio = false;
        store.commit(&paths.agent()).unwrap();
        let dedicated = run(None);
        assert!(!dedicated.native_listen && exposes_listen(&dedicated));
        assert_eq!(dedicated.listen.unwrap().model.id, api);
    }

    #[test]
    fn media_tools_are_bound_per_model_request_and_can_be_unbound() {
        let dir=tempfile::tempdir().unwrap();
        let root=dir.path().join("agent");
        let mut settings=AgentSettings {live_media:true,..Default::default()};
        let mut store=Store::default();
        let facts:Facts=serde_json::from_str(include_str!("../../../agent/models.json")).unwrap();
        let provider_id=Uuid::new_v4();
        let mut config=store.settings.clone();
        config.providers.push(ProviderConnection{id:provider_id,name:"lab".into(),source:Source::Google,custom:None});
        for fact in facts.facts.into_iter().filter(|f|matches!(f.slug.as_str(),"lyria-4"|"gemini-decision-2")){
            let id=ModelRef{provider_id,slug:fact.slug};
            if fact.spec.supports(Role::Decision,Source::Google){config.bindings.decision=Some(id.clone());}
            else {config.bindings.music=Some(id.clone());}
            config.models.push(EnabledModel{id,label:fact.label,spec:fact.spec,rates:None,price_from:None});
        }
        store.change(config,BTreeMap::from([(provider_id,"private-test-key".into())])).unwrap();
        store.commit(&root).unwrap();
        assert!(settings.music.is_none()&&settings.decision.is_none());
        let tools=settings.refresh_media(&root).unwrap();
        assert_eq!(tools.as_array().unwrap().len(),2);
        assert!(tools.to_string().contains("referenceAudio"));
        assert!(!tools.to_string().contains("private-test-key"));
        store.settings.bindings.music=None;
        store.commit(&root).unwrap();
        assert!(settings.music.is_some());
        let next=settings.refresh_media(&root).unwrap();
        assert_eq!(next.as_array().unwrap().len(),1);
        assert_eq!(next[0]["name"],"judge_audio");
        store.settings.bindings.decision=None;
        store.commit(&root).unwrap();
        assert!(settings.decision.is_some());
        assert_eq!(settings.refresh_media(&root).unwrap(),json!([]));
        assert!(!settings.tools().to_string().contains("judge_audio"));
        assert!(AgentSettings::default().refresh_media(&root).is_err());
    }
}
