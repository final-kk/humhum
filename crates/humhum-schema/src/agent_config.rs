use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Network {
    pub proxy_mode: ProxyMode,
    pub proxy_url: String,
    pub no_proxy: String,
}
impl Default for Network {
    fn default() -> Self {
        Self {
            proxy_mode: ProxyMode::System,
            proxy_url: String::new(),
            no_proxy: "localhost,127.0.0.1,::1".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    System,
    Direct,
    Http,
    Socks5,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Google,
    Openai,
    Chatgpt,
    Deepseek,
    Anthropic,
    Custom,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ApiStyle {
    Google,
    Openai,
    OpenaiCompatible,
    Anthropic,
    Deepseek,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomEndpoint {
    pub base_url: String,
    pub api_style: ApiStyle,
    pub requires_key: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderConnection {
    pub id: Uuid,
    pub name: String,
    pub source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<CustomEndpoint>,
}

impl ProviderConnection {
    pub fn endpoint(&self) -> Result<(&str, ApiStyle, bool), String> {
        match (self.source, &self.custom) {
            (Source::Openai, None) => Ok(("https://api.openai.com/v1", ApiStyle::Openai, true)),
            (Source::Chatgpt, None) => Ok(("https://api.openai.com/v1", ApiStyle::Openai, false)),
            (Source::Deepseek, None) => Ok(("https://api.deepseek.com", ApiStyle::Deepseek, true)),
            (Source::Anthropic, None) => {
                Ok(("https://api.anthropic.com/v1", ApiStyle::Anthropic, true))
            }
            (Source::Google, None) => Ok((
                "https://generativelanguage.googleapis.com/v1beta",
                ApiStyle::Google,
                true,
            )),
            (Source::Custom, Some(endpoint)) if !endpoint.base_url.trim().is_empty() => Ok((
                endpoint.base_url.trim_end_matches('/'),
                endpoint.api_style,
                endpoint.requires_key,
            )),
            _ => Err("自定义地址和认证方式只能用于自定义接入。".into()),
        }
    }
}

#[derive(
    Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(rename_all = "lowercase")]
pub enum Reasoning {
    Default,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(untagged)]
pub enum EffortValue {
    Level(String),
    Budget(u32),
    Omit,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Responses,
    Chat,
    Anthropic,
    Deepseek,
    Gemini,
    GeminiTts,
    OpenaiSpeech,
    Lyria,
    GeminiDecisions,
}
impl Protocol {
    pub fn style(self) -> ApiStyle {
        match self {
            Self::Gemini | Self::GeminiTts | Self::Lyria | Self::GeminiDecisions => ApiStyle::Google,
            Self::Chat => ApiStyle::OpenaiCompatible,
            Self::Anthropic => ApiStyle::Anthropic,
            Self::Deepseek => ApiStyle::Deepseek,
            Self::Responses | Self::OpenaiSpeech => ApiStyle::Openai,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Chat,
    Listen,
    Speech,
    Music,
    Decision,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ModelRef {
    pub provider_id: Uuid,
    pub slug: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ContextProfile {
    pub context_window: u32,
    pub max_input: u32,
    pub max_output: u32,
    pub output_reserve: u32,
    pub budget: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MusicCapabilities {
    pub continuation: bool,
    pub wav_output: bool,
    pub max_seconds: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_audio: Option<ReferenceAudio>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ReferenceAudio {
    pub min_seconds: u16,
    pub max_seconds: u16,
    pub instrumental_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ModelSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music: Option<MusicCapabilities>,
    pub protocol: Protocol,
    pub tools: bool,
    pub streaming: bool,
    pub images: bool,
    pub audio_input: bool,
    pub native_search: bool,
    pub directions: bool,
    pub voice: String,
    pub context: Option<ContextProfile>,
    pub reasoning: Reasoning,
    pub reasoning_map: BTreeMap<Reasoning, EffortValue>,
}
impl ModelSpec {
    pub fn supports(&self, role: Role, source: Source) -> bool {
        if source == Source::Chatgpt && (role != Role::Chat || self.protocol != Protocol::Responses)
        {
            return false;
        }
        match role {
            Role::Chat => {
                self.tools
                    && self.streaming
                    && matches!(
                        self.protocol,
                        Protocol::Gemini
                            | Protocol::Responses
                            | Protocol::Chat
                            | Protocol::Anthropic
                            | Protocol::Deepseek
                    )
            }
            Role::Listen => {
                self.audio_input && matches!(self.protocol, Protocol::Gemini | Protocol::Responses)
            }
            Role::Speech => matches!(self.protocol, Protocol::GeminiTts | Protocol::OpenaiSpeech),
            Role::Music => self.protocol == Protocol::Lyria,
            Role::Decision => self.protocol == Protocol::GeminiDecisions,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if let Some(m) = &self.music
            && (self.protocol != Protocol::Lyria || !(1..=600).contains(&m.max_seconds)
                || m.reference_audio.as_ref().is_some_and(|a|
                    a.min_seconds == 0 || a.min_seconds > a.max_seconds || a.max_seconds > 600))
        {
            return Err("音乐协议或参考时长无效，时长范围为 1–600 秒。".into());
        }
        let text = matches!(
            self.protocol,
            Protocol::Gemini
                | Protocol::Responses
                | Protocol::Chat
                | Protocol::Anthropic
                | Protocol::Deepseek
        );
        if text != self.context.is_some()
            || self.context.as_ref().is_some_and(|c| {
                c.max_input == 0
                    || c.max_output == 0
                    || c.output_reserve == 0
                    || c.output_reserve > c.max_output
                    || c.context_window <= c.output_reserve
                    || c.max_input > c.context_window
                    || c.max_output > c.context_window
                    || c.budget == Some(0)
            })
        {
            return Err("上下文窗口、输入输出上限或输出预留无效。".into());
        }
        if (!text
            && (self.tools
                || self.streaming
                || self.images
                || self.audio_input
                || self.native_search
                || !self.reasoning_map.is_empty()))
            || (matches!(self.protocol, Protocol::Chat | Protocol::Anthropic)
                && (self.audio_input || self.native_search))
            || (self.protocol == Protocol::Deepseek && self.audio_input)
            || (matches!(self.protocol, Protocol::GeminiTts | Protocol::OpenaiSpeech)
                && self.voice.trim().is_empty())
        {
            return Err("模型能力或音色与协议不匹配。".into());
        }
        if self.reasoning_map.contains_key(&Reasoning::Default)
            || (self.reasoning != Reasoning::Default
                && !self.reasoning_map.contains_key(&self.reasoning))
            || self.reasoning_map.values().any(|v| match v {
                EffortValue::Level(level) => level.trim().is_empty() || level.len() > 64,
                EffortValue::Budget(_) => self.protocol != Protocol::Gemini,
                EffortValue::Omit => false,
            })
        {
            return Err("推理强度映射无效，数值预算仅限 Gemini 协议。".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rates {
    /// Prices per million tokens plus a per-request component, all in one currency.
    pub currency: Currency,
    pub input: f64,
    pub cached: f64,
    pub output: f64,
    pub call: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Currency { CNY, USD, EUR }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all="camelCase")]
pub struct EnabledModel {
    pub id: ModelRef,
    #[serde(skip_serializing_if="Option::is_none")]
    pub rates: Option<Rates>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub price_from: Option<ModelRef>,
    pub label: String,
    pub spec: ModelSpec,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ModelFact {
    pub slug: String,
    pub label: String,
    pub spec: ModelSpec,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persistent_reasoning: bool,
    pub source_url: String,
    pub verified_on: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelBindings {
    pub chat: Option<ModelRef>,
    pub listen: Option<ModelRef>,
    pub speech: Option<ModelRef>,
    pub music: Option<ModelRef>,
    pub decision: Option<ModelRef>,
}
impl ModelBindings {
    pub fn get(&self, role: Role) -> Option<&ModelRef> {
        match role {
            Role::Chat => &self.chat,
            Role::Listen => &self.listen,
            Role::Speech => &self.speech,
            Role::Music => &self.music,
            Role::Decision => &self.decision,
        }
        .as_ref()
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentExecution {
    Tools,
    #[default]
    Script,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AgentBehavior {
    #[serde(default = "default_script_mode")]
    pub script_mode: bool,
    #[serde(default = "default_prefer_native_audio")]
    pub prefer_native_audio: bool,
    pub auto_attach_selection: bool,
    pub prompt_script: String,
    pub script_enabled: bool,
}
fn default_script_mode() -> bool {
    AgentExecution::default() == AgentExecution::Script
}
fn default_prefer_native_audio() -> bool {
    true
}
impl Default for AgentBehavior {
    fn default() -> Self {
        Self {
            script_mode: default_script_mode(),
            prefer_native_audio: default_prefer_native_audio(),
            auto_attach_selection: true,
            prompt_script: String::new(),
            script_enabled: false,
        }
    }
}

#[test]
fn new_chats_default_to_script_and_preserve_an_explicit_tools_preference() {
    assert_eq!(AgentExecution::default(), AgentExecution::Script);
    let behavior = AgentConfig::default().behavior;
    assert!(behavior.script_mode);
    let mut saved = serde_json::to_value(&behavior).unwrap();
    saved.as_object_mut().unwrap().remove("scriptMode");
    assert_eq!(serde_json::from_value::<AgentBehavior>(saved.clone()).unwrap(), behavior);
    saved["scriptMode"] = serde_json::Value::Bool(false);
    assert!(!serde_json::from_value::<AgentBehavior>(saved).unwrap().script_mode);
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchSettings>,
    pub revision: u64,
    pub behavior: AgentBehavior,
    pub providers: Vec<ProviderConnection>,
    pub models: Vec<EnabledModel>,
    #[serde(rename = "inactiveModels", skip_serializing_if = "Option::is_none")]
    pub inactive_models: Option<Vec<EnabledModel>>,
    pub facts: Vec<ModelFact>,
    pub bindings: ModelBindings,
}
impl AgentConfig {
    pub fn provider(&self, id: Uuid) -> Result<&ProviderConnection, String> {
        self.providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "找不到接入来源。".into())
    }
    pub fn resolve(&self, id: &ModelRef, role: Role) -> Result<&EnabledModel, String> {
        let provider = self.provider(id.provider_id)?;
        self.models
            .iter()
            .find(|m| &m.id == id && m.spec.supports(role, provider.source))
            .ok_or_else(|| "模型未启用或不支持此用途。".into())
    }
    pub fn validate(&self) -> Result<(), String> {
        let mut providers = HashSet::new();
        let mut names = HashSet::new();
        for provider in &self.providers {
            provider.endpoint()?;
            if !providers.insert(provider.id)
                || provider.name.trim().is_empty()
                || !names.insert(provider.name.trim().to_lowercase())
            {
                return Err("接入名称不能为空，名称和 ID 不能重复。".into());
            }
        }
        if let Some(search) = &self.search {
            search.validate(self)?;
        }
        let mut ids = HashSet::new();
        for model in self
            .models
            .iter()
            .chain(self.inactive_models.iter().flatten())
        {
            let provider = self.provider(model.id.provider_id)?;
            model.spec.validate()?;
            if let Some(prices)=&model.rates
                && [prices.input,prices.cached,prices.output,prices.call].iter().any(|n| !n.is_finite() || *n<0. || *n>1e12) {
                return Err("估算单价无效。".into());
            }
            if let Some(source)=&model.price_from
                && (provider.source!=Source::Chatgpt || model.rates.is_some() || source.slug!=model.id.slug
                || self.provider(source.provider_id)?.source==Source::Chatgpt
                || !self.models.iter().any(|m| &m.id==source && m.rates.is_some())) {
                return Err(format!("{} 需要选择一个已定价且型号相同的 API 接入，或清除价格引用。",model.label));
            }
            if !ids.insert(&model.id)
                || model.label.trim().is_empty()
                || !valid_slug(&model.id.slug)
                || model.spec.protocol.style() != provider.endpoint()?.1
            {
                return Err("模型 ID 重复、名称无效或协议与接入不符。".into());
            }
            if model.spec.native_search
                && !matches!(
                    provider.source,
                    Source::Google | Source::Openai | Source::Chatgpt | Source::Deepseek
                )
            {
                return Err("此接入不提供原生搜索。".into());
            }
            if provider.source == Source::Chatgpt
                && (model.spec.protocol != Protocol::Responses || model.spec.audio_input)
            {
                return Err("ChatGPT 订阅仅可使用受支持的 Responses 主推理能力。".into());
            }
        }
        for role in [Role::Chat, Role::Listen, Role::Speech, Role::Music, Role::Decision] {
            if let Some(id) = self.bindings.get(role) {
                self.resolve(id, role)?;
            }
        }
        for fact in &self.facts {
            fact.spec.validate()?;
            if !valid_slug(&fact.slug) || fact.verified_on.is_empty() || fact.source_url.is_empty()
            {
                return Err("模型规格缺少标识、来源或核实日期。".into());
            }
        }
        Ok(())
    }
}
fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 256
        && !slug.contains(['?', '#', '\\'])
        && !slug.chars().any(char::is_whitespace)
        && slug.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SearchKind {
    Deepseek,
    Tavily,
    Exa,
    Searxng,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SearchProvider {
    pub id: Uuid,
    pub name: String,
    pub kind: SearchKind,
    pub base_url: String,
    pub credential_id: Option<Uuid>,
    pub search: bool,
    pub fetch: bool,
    pub timeout_ms: u32,
    pub concurrency: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SearchSettings {
    pub native: bool,
    pub external: bool,
    pub default_search: Option<Uuid>,
    pub default_fetch: Option<Uuid>,
    pub providers: Vec<SearchProvider>,
}
impl SearchSettings {
    fn validate(&self, config: &AgentConfig) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for p in &self.providers {
            if !ids.insert(p.id)
                || config.provider(p.id).is_ok()
                || !names.insert(p.name.trim().to_lowercase())
                || p.name.trim().is_empty()
                || p.name.len() > 128
                || p.name.chars().any(char::is_control)
                || !(1000..=120000).contains(&p.timeout_ms)
                || !(1..=32).contains(&p.concurrency)
                || (p.kind == SearchKind::Searxng && p.fetch)
            {
                return Err("搜索接入的 ID、名称、能力、超时或并发数无效。".into());
            }
            if let Some(id) = p.credential_id
                && (p.kind != SearchKind::Deepseek
                    || p.base_url != "https://api.deepseek.com"
                    || config.provider(id)?.source != Source::Deepseek)
            {
                return Err("只能在 DeepSeek 官方搜索端点使用已有 DeepSeek 官方凭据。".into());
            }
        }
        if self
            .default_search
            .is_some_and(|id| !self.providers.iter().any(|p| p.id == id && p.search))
            || self
                .default_fetch
                .is_some_and(|id| !self.providers.iter().any(|p| p.id == id && p.fetch))
        {
            return Err("默认搜索或抓取接入不存在或未启用对应能力。".into());
        }
        Ok(())
    }
}
