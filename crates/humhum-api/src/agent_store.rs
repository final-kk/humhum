//! On-disk Agent configuration shared by the desktop writer and the daemon's
//! read-only configuration directory validation.
use humhum_paths::{read_json, reject_link};
use humhum_schema::agent_config::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

pub type Keys = BTreeMap<Uuid, Secret>;
#[derive(Serialize, Deserialize, Clone)]
#[serde(untagged, deny_unknown_fields)]
pub enum Secret {
    Model {
        source: Source,
        endpoint: String,
        style: ApiStyle,
        key: String,
    },
    Search {
        kind: SearchKind,
        endpoint: String,
        key: String,
    },
}
impl Secret {
    pub fn key(&self) -> &str {
        match self {
            Self::Model { key, .. } | Self::Search { key, .. } => key,
        }
    }
    pub fn matches(&self, p: &ProviderConnection) -> bool {
        matches!(self,Self::Model{source,endpoint,style,key:_} if p.source==*source
            && p.endpoint().is_ok_and(|(url,actual,required)| required && *style==actual && url==endpoint))
    }
    pub fn matches_search(&self, p: &SearchProvider) -> bool {
        matches!(self,Self::Search{kind,endpoint,..} if *kind==p.kind && *endpoint==p.base_url && p.credential_id.is_none())
    }
    pub fn valid_for(&self, config: &AgentConfig, id: Uuid) -> bool {
        config.provider(id).is_ok_and(|p| self.matches(p))
            || config.search.as_ref().is_some_and(|s| {
                s.providers
                    .iter()
                    .any(|p| p.id == id && self.matches_search(p))
            })
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchSettings>,
    pub revision: u64,
    pub behavior: AgentBehavior,
}
impl SettingsFile {
    pub fn from_config(root: &Path, settings: &AgentConfig) -> Self {
        let mut behavior = settings.behavior.clone();
        let script = Path::new(&behavior.prompt_script);
        if let Ok(relative) = script.strip_prefix(root)
            && relative.parent() == Some(Path::new("scripts"))
        {
            behavior.prompt_script = relative.to_string_lossy().into_owned();
        }
        Self {
            revision: settings.revision,
            search: settings.search.clone(),
            behavior,
        }
    }
    fn resolve(mut self, root: &Path) -> Result<Self, String> {
        let script = Path::new(&self.behavior.prompt_script);
        if !script.as_os_str().is_empty() && !script.is_absolute() {
            if script.parent() != Some(Path::new("scripts")) || script.file_name().is_none() {
                return Err("Agent 内置脚本路径无效。".into());
            }
            let local = root.join(script);
            for path in [root.join("scripts"), local.clone()] {
                if path.try_exists().map_err(err)? {
                    reject_link(&path).map_err(err)?;
                }
            }
            self.behavior.prompt_script = local.to_string_lossy().into_owned();
        }
        Ok(self)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFile {
    pub models: Vec<EnabledModel>,
    #[serde(rename = "inactiveModels", skip_serializing_if = "Option::is_none")]
    pub inactive_models: Option<Vec<EnabledModel>>,
    pub facts: Vec<ModelFact>,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct StoredAgent {
    pub settings: AgentConfig,
    pub keys: Keys,
}

fn err(e: std::io::Error) -> String {
    e.to_string()
}
fn required<T: serde::de::DeserializeOwned>(root: &Path, name: &str) -> Result<T, String> {
    let file = root.join(name);
    reject_link(&file).map_err(err)?;
    read_json(&file)
        .map_err(err)?
        .ok_or_else(|| format!("配置文件缺失：{name}"))
}

impl StoredAgent {
    pub fn read(root: &Path) -> Result<Self, String> {
        if !root.try_exists().map_err(err)? {
            return Ok(Self::default());
        }
        reject_link(root).map_err(err)?;
        if root.join(".pending.json").try_exists().map_err(err)? {
            return Err("Agent 配置尚未写入完成，请先启动对应的桌面应用恢复。".into());
        }
        if !root.join("settings.json").try_exists().map_err(err)? {
            for name in [
                "models.json",
                "providers.json",
                "bindings.json",
                "credentials.json",
            ] {
                if root.join(name).try_exists().map_err(err)? {
                    return Err("Agent 配置不完整。".into());
                }
            }
            return Ok(Self::default());
        }
        let SettingsFile {
            revision,
            behavior,
            search,
        } = required::<SettingsFile>(root, "settings.json")?.resolve(root)?;
        let ModelFile {
            models,
            inactive_models,
            facts,
        } = required(root, "models.json")?;
        let store = Self {
            settings: AgentConfig {
                revision,
                search,
                behavior,
                models,
                inactive_models,
                facts,
                providers: required(root, "providers.json")?,
                bindings: required(root, "bindings.json")?,
            },
            keys: required(root, "credentials.json")?,
        };
        store.validate()?;
        Ok(store)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.settings.validate()?;
        for p in &self.settings.providers {
            validate_provider(p)?;
        }
        for p in self.settings.search.iter().flat_map(|s| &s.providers) {
            validate_endpoint(&p.base_url)?;
        }
        for (id, key) in &self.keys {
            if !key.valid_for(&self.settings, *id)
                || key.key().trim().is_empty()
                || key.key().chars().any(char::is_control)
            {
                return Err("凭据与接入地址不匹配或密钥无效。".into());
            }
        }
        Ok(())
    }
}
pub fn validate_provider(p: &ProviderConnection) -> Result<(), String> {
    validate_endpoint(p.endpoint()?.0)
}
fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    let url = url::Url::parse(endpoint).map_err(|_| "模型接入地址无效")?;
    if !(url.scheme() == "https"
        || url.scheme() == "http"
            && (url.host_str() == Some("localhost")
                || url.host_str().is_some_and(|s| {
                    s.trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
                })))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("接入地址须为 HTTPS 或本机回环 HTTP，不允许内嵌认证或查询参数。".into());
    }
    Ok(())
}
