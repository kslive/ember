//! config.json / generation_config.json parsing (mlx-swift-lm `BaseConfiguration`,
//! `Qwen3Configuration`, `GenerationConfigFile`).
use crate::LlmError;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// `BaseConfiguration.Quantization` (`mode` optional, default affine).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quantization {
    pub group_size: i32,
    pub bits: i32,
    pub mode: String,
}

impl Quantization {
    fn parse(v: &Value) -> Option<Quantization> {
        let o = v.as_object()?;
        Some(Quantization {
            group_size: o.get("group_size")?.as_i64()? as i32,
            bits: o.get("bits")?.as_i64()? as i32,
            mode: o.get("mode").and_then(Value::as_str).unwrap_or("affine").to_owned(),
        })
    }
}

/// `BaseConfiguration`: model type, (per-layer) quantization, EOS ids.
#[derive(Clone, Debug)]
pub struct BaseConfiguration {
    pub model_type: String,
    /// Default quantization (`quantization` / `quantization_config`).
    pub quantization: Option<Quantization>,
    /// Per-layer overrides: `Some(q)` = quantize with q, `None` = skip (`false`).
    pub per_layer_quantization: HashMap<String, Option<Quantization>>,
    pub eos_token_ids: Option<Vec<i64>>,
}

impl BaseConfiguration {
    /// `PerLayerQuantization.quantization(layer:)`.
    pub fn quantization_for(&self, layer: &str) -> Option<&Quantization> {
        match self.per_layer_quantization.get(layer) {
            Some(q) => q.as_ref(),
            None => self.quantization.as_ref(),
        }
    }

    pub fn parse(json: &Value) -> Result<BaseConfiguration, LlmError> {
        let model_type = json
            .get("model_type")
            .and_then(Value::as_str)
            .ok_or_else(|| LlmError::Config("config.json: missing model_type".into()))?
            .to_owned();
        let qv = json.get("quantization").or_else(|| json.get("quantization_config"));
        let mut quantization = None;
        let mut per_layer = HashMap::new();
        if let Some(Value::Object(o)) = qv {
            quantization = Quantization::parse(qv.unwrap());
            for (k, v) in o {
                match v {
                    Value::Bool(false) => {
                        per_layer.insert(k.clone(), None);
                    }
                    Value::Object(_) => {
                        if let Some(q) = Quantization::parse(v) {
                            per_layer.insert(k.clone(), Some(q));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(BaseConfiguration {
            model_type,
            quantization,
            per_layer_quantization: per_layer,
            eos_token_ids: int_or_int_array(json.get("eos_token_id")),
        })
    }
}

/// `IntOrIntArray`.
pub(crate) fn int_or_int_array(v: Option<&Value>) -> Option<Vec<i64>> {
    match v? {
        Value::Number(n) => n.as_i64().map(|i| vec![i]),
        Value::Array(a) => a.iter().map(Value::as_i64).collect(),
        _ => None,
    }
}

/// `Qwen3Configuration` (`MLXLLM/Models/Qwen3.swift:205-275`).
#[derive(Clone, Debug)]
pub struct Qwen3Configuration {
    pub hidden_size: i32,
    pub hidden_layers: usize,
    pub intermediate_size: i32,
    pub attention_heads: i32,
    pub rms_norm_eps: f32,
    pub vocabulary_size: i32,
    pub kv_heads: i32,
    pub rope_theta: f32,
    pub head_dim: i32,
    pub rope_scaling: Option<Value>,
    /// RoPE `scale` from `initializeRope` (`RoPEUtils.swift:427-434`): 1, or `1 / factor` for
    /// `rope_scaling.type == "linear"`.
    pub rope_scale: f32,
    pub tie_word_embeddings: bool,
    pub max_position_embeddings: i32,
}

impl Qwen3Configuration {
    pub fn parse(json: &Value) -> Result<Qwen3Configuration, LlmError> {
        let req_i = |k: &str| -> Result<i64, LlmError> {
            json.get(k)
                .and_then(Value::as_i64)
                .ok_or_else(|| LlmError::Config(format!("config.json: missing or invalid {k}")))
        };
        let req_f = |k: &str| -> Result<f64, LlmError> {
            json.get(k)
                .and_then(Value::as_f64)
                .ok_or_else(|| LlmError::Config(format!("config.json: missing or invalid {k}")))
        };
        let rope_scaling = json.get("rope_scaling").filter(|v| !v.is_null()).cloned();
        // initializeRope: type = (config["type"] ?? config["rope_type"]) if it is a string, else
        // "default"; default/linear → plain RoPE; other types are not ported (Ember's catalog is
        // all `rope_scaling: null`).
        let rope_type = rope_scaling
            .as_ref()
            .and_then(|rs| rs.get("type").or_else(|| rs.get("rope_type")))
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        let rope_scale = match rope_type.as_str() {
            "default" => 1.0,
            "linear" => {
                let factor = rope_scaling.as_ref().and_then(|rs| rs.get("factor")).and_then(|f| {
                    f.as_f64().or_else(|| f.as_str().and_then(|s| s.parse::<f64>().ok()))
                });
                factor.map(|f| 1.0 / f as f32).unwrap_or(1.0)
            }
            other => return Err(LlmError::Config(format!("unsupported rope_scaling type {other}"))),
        };
        Ok(Qwen3Configuration {
            hidden_size: req_i("hidden_size")? as i32,
            hidden_layers: req_i("num_hidden_layers")? as usize,
            intermediate_size: req_i("intermediate_size")? as i32,
            attention_heads: req_i("num_attention_heads")? as i32,
            rms_norm_eps: req_f("rms_norm_eps")? as f32,
            vocabulary_size: req_i("vocab_size")? as i32,
            kv_heads: req_i("num_key_value_heads")? as i32,
            rope_theta: json.get("rope_theta").and_then(Value::as_f64).map(|v| v as f32).unwrap_or(1_000_000.0),
            head_dim: req_i("head_dim")? as i32,
            rope_scaling,
            rope_scale,
            tie_word_embeddings: json.get("tie_word_embeddings").and_then(Value::as_bool).unwrap_or(false),
            max_position_embeddings: json.get("max_position_embeddings").and_then(Value::as_i64).unwrap_or(32768)
                as i32,
        })
    }
}

/// `GenerationConfigFile`: EOS override + stop strings (`stop_strings` ∪ `stop`).
#[derive(Clone, Debug, Default)]
pub struct GenerationConfigFile {
    pub eos_token_ids: Option<Vec<i64>>,
    pub stop_strings: BTreeSet<String>,
}

impl GenerationConfigFile {
    /// `try? JSONDecoder().decode(...)` of `<dir>/generation_config.json`; absent/invalid → None.
    pub fn load(dir: &Path) -> Option<GenerationConfigFile> {
        let data = std::fs::read(dir.join("generation_config.json")).ok()?;
        let json: Value = serde_json::from_slice(&data).ok()?;
        if !json.is_object() {
            return None;
        }
        let mut stop_strings = BTreeSet::new();
        for key in ["stop_strings", "stop"] {
            match json.get(key) {
                Some(Value::Array(a)) if a.iter().all(Value::is_string) => {
                    stop_strings.extend(a.iter().filter_map(Value::as_str).map(str::to_owned));
                }
                Some(Value::String(s)) => {
                    stop_strings.insert(s.clone());
                }
                _ => {}
            }
        }
        let eos = match json.get("eos_token_id") {
            None | Some(Value::Null) => None,
            Some(v) => Some(int_or_int_array(Some(v))?),
        };
        Some(GenerationConfigFile { eos_token_ids: eos, stop_strings })
    }
}
