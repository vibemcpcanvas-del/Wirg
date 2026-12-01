//! Extensible Safety Gate adapter interface and thin HTTP transport adapter
//! for external watcher services (such as `myoi` at `http://127.0.0.1:8000`).
//! Keeps policy/classification logic completely decoupled from the adapter boundary.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

pub const DEFAULT_WATCHER_BASE_URL: &str = "http://127.0.0.1:8000";
pub const DEFAULT_VISION_BASE_URL: &str = DEFAULT_WATCHER_BASE_URL;
pub const MAX_VISION_FRAME_BYTES: usize = 8 * 1024 * 1024;

static SHARED_PROBE_CLIENT: std::sync::OnceLock<reqwest::blocking::Client> = std::sync::OnceLock::new();

fn is_loopback_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let host_ok = |prefix: &str| {
        if let Some(after) = rest.strip_prefix(prefix) {
            after.is_empty() || after.starts_with(':') || after.starts_with('/')
        } else {
            false
        }
    };
    host_ok("127.0.0.1") || host_ok("localhost") || host_ok("[::1]")
}

#[derive(Debug, Error)]
pub enum GateAdapterError {
    #[error("watcher unreachable: {0}")]
    Unreachable(String),
    #[error("watcher HTTP error ({status}): {detail}")]
    Http { status: u16, detail: String },
    #[error("capture unavailable: {0}")]
    CaptureUnavailable(String),
    #[error("invalid watcher payload: {0}")]
    InvalidPayload(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum GateDecision {
    Allow,
    Halt {
        source: String,
        reason: String,
        metadata: Value,
    },
}

/// Pluggable gate boundary: any watcher implementation returns `Allow` or `Halt`.
pub trait SafetyGateAdapter: Send + Sync {
    fn gate_id(&self) -> &str;
    fn is_online(&self) -> bool;
    fn evaluate_gate(&self) -> GateDecision;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionServerStatus {
    pub status: String,
    pub service: String,
    #[serde(default)]
    pub version: String,
    #[serde(rename = "apiConfigured", default)]
    pub api_configured: bool,
    #[serde(rename = "mockMode", default)]
    pub mock_mode: bool,
    #[serde(default)]
    pub capture: Value,
    #[serde(default)]
    pub onnx: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionDetection {
    #[serde(rename = "class")]
    pub class_id: i64,
    #[serde(default)]
    pub name: String,
    pub confidence: f64,
    #[serde(rename = "box")]
    pub bbox: BoundingBox,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictResponse {
    pub success: bool,
    #[serde(rename = "coordinateSpace", default)]
    pub coordinate_space: String,
    #[serde(rename = "inferenceWidth", default)]
    pub inference_width: u32,
    #[serde(rename = "inferenceHeight", default)]
    pub inference_height: u32,
    #[serde(default)]
    pub results: Vec<VisionDetection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictOptions {
    pub imgsz: u32,
    pub conf: f64,
    pub iou: f64,
    pub use_cloud: bool,
    pub use_onnx: bool,
}

impl Default for PredictOptions {
    fn default() -> Self {
        Self {
            imgsz: 640,
            conf: 0.25,
            iou: 0.45,
            use_cloud: false,
            use_onnx: true,
        }
    }
}

pub fn build_predict_multipart_body(
    boundary: &str,
    jpeg_bytes: &[u8],
    options: &PredictOptions,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(jpeg_bytes.len() + 384);
    let mut push_field = |name: &str, value: &str| {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    };
    push_field("imgsz", &options.imgsz.to_string());
    push_field("conf", &options.conf.to_string());
    push_field("iou", &options.iou.to_string());
    push_field("useCloud", if options.use_cloud { "true" } else { "false" });
    push_field("useOnnx", if options.use_onnx { "true" } else { "false" });
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"frame.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(jpeg_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Pure transport + caller-injected predicate adapter for HTTP watcher services (e.g. `myoi`).
pub struct HttpWatcherGateAdapter {
    id: String,
    base_url: String,
    client: reqwest::blocking::Client,
    options: PredictOptions,
    pub fail_closed_on_error: bool,
    evaluator: Box<dyn Fn(&PredictResponse) -> GateDecision + Send + Sync>,
}

impl HttpWatcherGateAdapter {
    pub fn new<F>(
        id: impl Into<String>,
        base_url: impl Into<String>,
        timeout: Duration,
        options: PredictOptions,
        evaluator: F,
    ) -> Result<Self, GateAdapterError>
    where
        F: Fn(&PredictResponse) -> GateDecision + Send + Sync + 'static,
    {
        let normalized_url = base_url.into().trim_end_matches('/').to_string();
        if !is_loopback_http_url(&normalized_url) {
            return Err(GateAdapterError::InvalidPayload(format!(
                "watcher base_url must target loopback (127.0.0.1/localhost), got: {normalized_url}"
            )));
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| GateAdapterError::Unreachable(e.to_string()))?;
        Ok(Self {
            id: id.into(),
            base_url: normalized_url,
            client,
            options,
            fail_closed_on_error: true,
            evaluator: Box::new(evaluator),
        })
    }

    pub fn with_fail_closed_on_error(mut self, fail_closed_on_error: bool) -> Self {
        self.fail_closed_on_error = fail_closed_on_error;
        self
    }

    pub fn fail_closed_on_error(&self) -> bool {
        self.fail_closed_on_error
    }

    fn error_decision(&self, error: impl ToString) -> GateDecision {
        if self.fail_closed_on_error {
            GateDecision::Halt {
                source: self.id.clone(),
                reason: error.to_string(),
                metadata: serde_json::json!({"fail_closed_on_error": true}),
            }
        } else {
            GateDecision::Allow
        }
    }

    pub fn probe_status(&self) -> Result<VisionServerStatus, GateAdapterError> {
        let resp = self
            .client
            .get(format!("{}/api/status", self.base_url))
            .send()
            .map_err(|e| GateAdapterError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(GateAdapterError::Http {
                status: resp.status().as_u16(),
                detail: resp.text().unwrap_or_default(),
            });
        }
        resp.json::<VisionServerStatus>()
            .map_err(|e| GateAdapterError::InvalidPayload(e.to_string()))
    }

    pub fn fetch_frame(&self) -> Result<Vec<u8>, GateAdapterError> {
        let resp = self
            .client
            .get(format!("{}/api/capture/frame", self.base_url))
            .send()
            .map_err(|e| GateAdapterError::Unreachable(e.to_string()))?;
        if resp.status().as_u16() == 503 {
            return Err(GateAdapterError::CaptureUnavailable(
                resp.text().unwrap_or_default(),
            ));
        }
        if !resp.status().is_success() {
            return Err(GateAdapterError::Http {
                status: resp.status().as_u16(),
                detail: resp.text().unwrap_or_default(),
            });
        }
        if let Some(len) = resp.content_length() {
            if (len as usize) > MAX_VISION_FRAME_BYTES {
                return Err(GateAdapterError::InvalidPayload(format!(
                    "frame exceeds {MAX_VISION_FRAME_BYTES} byte cap"
                )));
            }
        }
        use std::io::Read;
        let mut buf = Vec::new();
        resp.take((MAX_VISION_FRAME_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| GateAdapterError::InvalidPayload(e.to_string()))?;
        if buf.len() > MAX_VISION_FRAME_BYTES {
            return Err(GateAdapterError::InvalidPayload(format!(
                "frame exceeds {MAX_VISION_FRAME_BYTES} byte cap"
            )));
        }
        Ok(buf)
    }

    pub fn predict_frame(&self, jpeg_bytes: &[u8]) -> Result<PredictResponse, GateAdapterError> {
        let boundary = format!("ar_gate_{}", Uuid::new_v4().simple());
        let body = build_predict_multipart_body(&boundary, jpeg_bytes, &self.options);
        let resp = self
            .client
            .post(format!("{}/api/predict", self.base_url))
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .map_err(|e| GateAdapterError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(GateAdapterError::Http {
                status: resp.status().as_u16(),
                detail: resp.text().unwrap_or_default(),
            });
        }
        resp.json::<PredictResponse>()
            .map_err(|e| GateAdapterError::InvalidPayload(e.to_string()))
    }

    pub fn probe_localhost_online(timeout: Duration) -> bool {
        // Fast TCP pre-check avoids spawning a reqwest/tokio blocking runtime when port 8000 is closed.
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 8000));
        let tcp_timeout = timeout.min(Duration::from_millis(25));
        if std::net::TcpStream::connect_timeout(&addr, tcp_timeout).is_err() {
            return false;
        }
        let client = SHARED_PROBE_CLIENT.get_or_init(|| {
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_millis(250))
                .build()
                .unwrap_or_else(|_| reqwest::blocking::Client::new())
        });
        client
            .get(format!("{DEFAULT_WATCHER_BASE_URL}/api/status"))
            .timeout(timeout)
            .send()
            .ok()
            .filter(|r| r.status().is_success())
            .and_then(|r| r.json::<VisionServerStatus>().ok())
            .map(|s| s.status.eq_ignore_ascii_case("online"))
            .unwrap_or(false)
    }
}

impl SafetyGateAdapter for HttpWatcherGateAdapter {
    fn gate_id(&self) -> &str {
        &self.id
    }

    fn is_online(&self) -> bool {
        self.probe_status()
            .map(|s| s.status.eq_ignore_ascii_case("online"))
            .unwrap_or(false)
    }

    fn evaluate_gate(&self) -> GateDecision {
        let frame = match self.fetch_frame() {
            Ok(frame) => frame,
            Err(error) => return self.error_decision(error),
        };
        match self.predict_frame(&frame) {
            Ok(pred) if pred.success => (self.evaluator)(&pred),
            Ok(_) => self.error_decision("watcher inference returned success=false"),
            Err(error) => self.error_decision(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestGate<F: Fn() -> GateDecision + Send + Sync> {
        id: &'static str,
        online: bool,
        check: F,
    }

    impl<F: Fn() -> GateDecision + Send + Sync> SafetyGateAdapter for TestGate<F> {
        fn gate_id(&self) -> &str {
            self.id
        }
        fn is_online(&self) -> bool {
            self.online
        }
        fn evaluate_gate(&self) -> GateDecision {
            (self.check)()
        }
    }

    #[test]
    fn custom_gate_adapter_accepts_arbitrary_external_verdict() {
        let gate = TestGate {
            id: "custom_watcher",
            online: true,
            check: || GateDecision::Halt {
                source: "custom_watcher".into(),
                reason: "external trigger condition met".into(),
                metadata: serde_json::json!({"class": "alert", "confidence": 0.9}),
            },
        };
        assert_eq!(gate.gate_id(), "custom_watcher");
        assert!(gate.is_online());
        assert!(matches!(gate.evaluate_gate(), GateDecision::Halt { .. }));
    }

    #[test]
    fn parses_watcher_status_and_predict_without_fixed_dims() {
        let status_json =
            r#"{"status":"online","service":"SCHALE Tactical Tracking Server","version":"1.0.0"}"#;
        let parsed: VisionServerStatus = serde_json::from_str(status_json).unwrap();
        assert_eq!(parsed.status, "online");

        let pred_json = r#"{"success":true,"inferenceWidth":640,"inferenceHeight":640,"results":[{"class":5,"name":"custom_event","confidence":0.88,"box":{"x1":1.0,"y1":2.0,"x2":3.0,"y2":4.0},"source":"onnx_local"}]}"#;
        let pred: PredictResponse = serde_json::from_str(pred_json).unwrap();
        assert_eq!(pred.results.len(), 1);
        assert_eq!(pred.results[0].name, "custom_event");
    }

    #[test]
    fn http_gate_defaults_to_fail_closed_and_can_be_explicitly_open() {
        let gate = HttpWatcherGateAdapter::new(
            "watcher",
            "http://127.0.0.1:1",
            Duration::from_millis(1),
            PredictOptions::default(),
            |_| GateDecision::Allow,
        )
        .unwrap();
        assert!(gate.fail_closed_on_error());
        assert!(matches!(gate.evaluate_gate(), GateDecision::Halt { .. }));

        let open_gate = HttpWatcherGateAdapter::new(
            "watcher",
            "http://127.0.0.1:1",
            Duration::from_millis(1),
            PredictOptions::default(),
            |_| GateDecision::Allow,
        )
        .unwrap()
        .with_fail_closed_on_error(false);
        assert!(!open_gate.fail_closed_on_error());
        assert_eq!(open_gate.evaluate_gate(), GateDecision::Allow);
    }
}
