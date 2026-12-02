use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub id: Value,
    pub result: Option<Value>,
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct MiningNotify {
    pub job_id: String,
    pub prev_hash: String,
    pub coinbase_1: String,
    pub coinbase_2: String,
    pub merkle_branch: Vec<String>,
    pub version: String,
    pub nbits: String,
    pub ntime: String,
    pub clean_jobs: bool,
}

impl MiningNotify {
    pub fn from_params(params: &Value) -> Result<Self, super::super::error::Error> {
        let arr = params.as_array()
            .ok_or_else(|| super::super::error::Error::Protocol("mining.notify params not an array".into()))?;

        if arr.len() < 9 {
            return Err(super::super::error::Error::Protocol(
                format!("mining.notify too few params: {}", arr.len())
            ));
        }

        Ok(Self {
            job_id: arr[0].as_str().unwrap_or("").to_string(),
            prev_hash: arr[1].as_str().unwrap_or("").to_string(),
            coinbase_1: arr[2].as_str().unwrap_or("").to_string(),
            coinbase_2: arr[3].as_str().unwrap_or("").to_string(),
            merkle_branch: arr[4].as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            version: arr[5].as_str().unwrap_or("").to_string(),
            nbits: arr[6].as_str().unwrap_or("").to_string(),
            ntime: arr[7].as_str().unwrap_or("").to_string(),
            clean_jobs: arr[8].as_bool().unwrap_or(true),
        })
    }
}

#[derive(Debug, Clone)]
pub struct JobParams {
    pub blob: Vec<u8>,
    pub job_id: String,
    pub target: String,
    pub seed_hash: String,
    pub height: u64,
}

pub fn build_subscribe_request() -> JsonRpcRequest {
    JsonRpcRequest {
        id: Value::from(1),
        method: "mining.subscribe".into(),
        params: Value::Array(vec![
            Value::String("DodaRig/0.1.0".into()),
        ]),
    }
}

pub fn build_authorize_request(user: &str, pass: &str) -> JsonRpcRequest {
    JsonRpcRequest {
        id: Value::from(2),
        method: "mining.authorize".into(),
        params: Value::Array(vec![
            Value::String(user.into()),
            Value::String(pass.into()),
        ]),
    }
}

pub fn build_submit_request(
    user: &str,
    job_id: &str,
    extranonce_2: &str,
    ntime: &str,
    nonce: &str,
) -> JsonRpcRequest {
    JsonRpcRequest {
        id: Value::from(4),
        method: "mining.submit".into(),
        params: Value::Array(vec![
            Value::String(user.into()),
            Value::String(job_id.into()),
            Value::String(extranonce_2.into()),
            Value::String(ntime.into()),
            Value::String(nonce.into()),
        ]),
    }
}

/// Convert a difficulty scalar into a 256-bit target: Target = floor((2^256 - 1) / difficulty).
pub fn difficulty_to_target(difficulty: u64) -> [u8; 32] {
    let diff = difficulty.max(1) as u128;
    let mut target = [0u8; 32];
    let mut remainder: u128 = 0;
    for byte in target.iter_mut() {
        let val = (remainder << 8) | 0xFF;
        *byte = (val / diff) as u8;
        remainder = val % diff;
    }
    target
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_subscribe_request() {
        let req = build_subscribe_request();
        assert_eq!(req.id, Value::from(1));
        assert_eq!(req.method, "mining.subscribe");
        assert_eq!(req.params[0], "DodaRig/0.1.0");
    }

    #[test]
    fn test_build_authorize_request() {
        let req = build_authorize_request("user1", "x");
        assert_eq!(req.id, Value::from(2));
        assert_eq!(req.method, "mining.authorize");
        assert_eq!(req.params[0], "user1");
        assert_eq!(req.params[1], "x");
    }

    #[test]
    fn test_build_submit_request() {
        let req = build_submit_request("user1", "42", "00", "181c1591", "a1b2c3d4");
        assert_eq!(req.id, Value::from(4));
        assert_eq!(req.method, "mining.submit");
        assert_eq!(req.params[0], "user1");
        assert_eq!(req.params[1], "42");
        assert_eq!(req.params[2], "00");
        assert_eq!(req.params[3], "181c1591");
        assert_eq!(req.params[4], "a1b2c3d4");
    }

    #[test]
    fn test_mining_notify_from_valid_params() {
        let params = serde_json::json!([
            "1", "abcd", "01000000", "ffffffff",
            ["merkle1", "merkle2"], "20000000", "1a0d0f00", "181c1591", true
        ]);
        let notify = MiningNotify::from_params(&params).unwrap();
        assert_eq!(notify.job_id, "1");
        assert_eq!(notify.prev_hash, "abcd");
        assert_eq!(notify.merkle_branch, vec!["merkle1", "merkle2"]);
        assert!(notify.clean_jobs);
    }

    #[test]
    fn test_mining_notify_too_few_params() {
        let params = serde_json::json!(["1", "abcd"]);
        let result = MiningNotify::from_params(&params);
        assert!(result.is_err());
    }

    #[test]
    fn test_mining_notify_non_array_params() {
        let params = serde_json::json!("invalid");
        let result = MiningNotify::from_params(&params);
        assert!(result.is_err());
    }

    #[test]
    fn test_difficulty_to_target() {
        assert_eq!(difficulty_to_target(1), [0xFF; 32]);
        assert_eq!(difficulty_to_target(0), [0xFF; 32]);
        let t2 = difficulty_to_target(2);
        assert_eq!(t2[0], 0x7F);
        assert_eq!(t2[1], 0xFF);
        let t256 = difficulty_to_target(256);
        assert_eq!(t256[0], 0x00);
        assert_eq!(t256[1], 0xFF);
    }

    #[test]
    fn test_json_rpc_response_parse_success() {
        let json = r#"{"id":1,"result":{"status":"OK"},"error":null}"#;
        let resp: JsonRpcResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.id, Value::from(1));
        assert!(resp.result.is_some());
        assert!(resp.error.is_none());
    }

    #[test]
    fn test_json_rpc_response_parse_error() {
        let json = r#"{"id":1,"result":null,"error":{"code":-1,"message":"low difficulty"}}"#;
        let resp: JsonRpcResponse = serde_json::from_str(json).unwrap();
        assert!(resp.result.is_none());
        assert_eq!(resp.error.as_ref().unwrap().code, -1);
    }

    #[test]
    fn test_json_rpc_request_serde_roundtrip() {
        let req = build_subscribe_request();
        let json = serde_json::to_string(&req).unwrap();
        let parsed: JsonRpcRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.method, req.method);
        assert_eq!(parsed.id, req.id);
    }
}
