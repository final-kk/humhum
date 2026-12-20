use crate::{Error, Result, hash, invalid};
use ort::{session::Session, value::Tensor};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokenizers::{Tokenizer, TruncationParams};

pub(crate) const DIM: usize = 384;
const LENGTH: usize = 128;
pub(crate) const MODEL_SHA: &str =
    "dd476dd0c2514e9b9be83aeb3853fac0763e0bdf4a71645407587d77c48a2d88";
const TOKENIZER_SHA: &str = "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39";
const REVISION: &str = "614241f622f53c4eeff9890bdc4f31cfecc418b3";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelInfo {
    pub name: String,
    pub revision: String,
    pub engine: String,
    pub dimensions: usize,
    pub max_tokens: usize,
    pub model_sha256: String,
    pub tokenizer_sha256: String,
}

impl ModelInfo {
    pub fn validate(&self) -> Result<()> {
        if self.name != "intfloat/multilingual-e5-small"
            || self.revision != REVISION
            || self.engine != "e5-mean-l2-v1"
            || self.dimensions != DIM
            || self.max_tokens != LENGTH
            || self.model_sha256 != MODEL_SHA
            || self.tokenizer_sha256 != TOKENIZER_SHA
        {
            return invalid("不支持的嵌入模型或预处理参数，请使用与知识包匹配的模型版本");
        }
        Ok(())
    }
}

pub(crate) struct ModelFiles {
    model: Vec<u8>,
    tokenizer: Vec<u8>,
    manifest: Vec<u8>,
}

impl ModelFiles {
    pub fn read(root: &Path) -> Result<Self> {
        fn checked(root: &Path, name: &str, max: u64) -> Result<Vec<u8>> {
            let path = root.join(name);
            humhum_paths::reject_link(&path)?;
            if !path.is_file() || path.metadata()?.len() > max {
                return invalid(format!("无效模型文件 {name}"));
            }
            Ok(std::fs::read(path)?)
        }
        let manifest = checked(root, "model.json", 8192)?;
        serde_json::from_slice::<ModelInfo>(&manifest)?.validate()?;
        let model = checked(root, "model.onnx", 120_000_000)?;
        let tokenizer = checked(root, "tokenizer.json", 18_000_000)?;
        if hash(&model) != MODEL_SHA || hash(&tokenizer) != TOKENIZER_SHA {
            return invalid("模型或分词器文件指纹不匹配");
        }
        Ok(Self {
            model,
            tokenizer,
            manifest,
        })
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        std::fs::create_dir_all(root)?;
        humhum_paths::reject_link(root)?;
        for (name, data) in [
            ("model.onnx", &self.model),
            ("tokenizer.json", &self.tokenizer),
            ("model.json", &self.manifest),
        ] {
            humhum_paths::write_bytes(&root.join(name), data)?;
        }
        Ok(())
    }
}

pub(crate) struct Encoder {
    session: Session,
    tokenizer: Tokenizer,
}

fn inference(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("嵌入模型推理失败 {e}"))
}

impl Encoder {
    pub fn open(files: &ModelFiles, runtime: &Path) -> Result<Self> {
        if !runtime.is_file() {
            return invalid(format!("缺少 ONNX Runtime {}", runtime.display()));
        }
        let env = humhum_onnx::environment(runtime).map_err(inference)?;
        let session = Session::builder(&env)
            .map_err(inference)?
            .with_intra_threads(3)
            .map_err(inference)?
            .with_inter_threads(1)
            .map_err(inference)?
            .commit_from_memory(&files.model)
            .map_err(inference)?;
        let mut tokenizer = Tokenizer::from_bytes(&files.tokenizer).map_err(inference)?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: LENGTH,
                ..Default::default()
            }))
            .map_err(inference)?;
        tokenizer.with_padding(None);
        Ok(Self { session, tokenizer })
    }

    pub fn encode(&mut self, text: &str, query: bool) -> Result<Vec<f32>> {
        let prefix = if query { "query: " } else { "passage: " };
        let enc = self
            .tokenizer
            .encode(format!("{prefix}{text}"), true)
            .map_err(inference)?;
        let len = enc.len();
        let tensor = |data: Vec<i64>| Tensor::from_array(([1, len], data)).map_err(inference);
        let ids = tensor(enc.get_ids().iter().map(|v| i64::from(*v)).collect())?;
        // No batch padding for individual interactive requests.
        let mask = tensor(vec![1; len])?;
        let types = tensor(vec![0; len])?;
        let out = self.session.run(ort::inputs!["input_ids" => ids, "attention_mask" => mask, "token_type_ids" => types]).map_err(inference)?;
        let result = out
            .get("last_hidden_state")
            .ok_or_else(|| inference("缺少 last_hidden_state"))?;
        let (_, hidden) = result.try_extract_tensor::<f32>().map_err(inference)?;
        if hidden.len() != len * DIM || len == 0 {
            return invalid("嵌入模型输出维度错误");
        }
        let mut vector = vec![0f32; DIM];
        for token in hidden.as_chunks::<DIM>().0 {
            for (dst, val) in vector.iter_mut().zip(token) {
                *dst += val;
            }
        }
        // L2 normalization cancels the denominator of the mean.
        let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
        if !norm.is_finite() || norm < 1e-8 {
            return invalid("嵌入模型输出不可用");
        }
        for x in &mut vector {
            *x /= norm;
        }
        Ok(vector)
    }
}
