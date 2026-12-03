//! Zero-dependency POSIX-style Governance Kernel ABI for Wirg v4.0.
//!
//! `wirg-abi` defines the strict boundary (5 Port Traits + Value Types)
//! separating the pure functional core (`wirg-core`) from OS, network,
//! storage, and UI adapters.

#![forbid(unsafe_code)]

use std::fmt;

pub mod testing;

/// Minimum token budget required for LLM rule mapping responses to avoid JSON truncation.
pub const MIN_LLM_MAX_TOKENS: u32 = 4096;

/// Strictly monotonic timestamp in milliseconds provided by `ClockPort`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MonotonicMs(pub u64);

impl MonotonicMs {
    /// Returns the elapsed milliseconds since `earlier`, saturating at zero.
    #[must_use]
    pub const fn saturating_sub(self, earlier: Self) -> u64 {
        self.0.saturating_sub(earlier.0)
    }

    /// Advances the timestamp by `delta_ms`, saturating at `u64::MAX`.
    #[must_use]
    pub const fn saturating_add(self, delta_ms: u64) -> Self {
        Self(self.0.saturating_add(delta_ms))
    }
}

/// Platform-agnostic identifier for an OS window handle.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TargetWindowId(String);

impl TargetWindowId {
    /// Creates a validated non-empty window identifier.
    ///
    /// # Errors
    /// Returns [`AbiError::InvalidInput`] if `raw` is empty or whitespace-only.
    pub fn new(raw: impl Into<String>) -> Result<Self, AbiError> {
        let trimmed = raw.into().trim().to_string();
        if trimmed.is_empty() {
            return Err(AbiError::InvalidInput(
                "window id must not be empty".to_string(),
            ));
        }
        Ok(Self(trimmed))
    }

    /// Returns the underlying identifier string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Metadata describing an enumerated OS window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetWindowInfo {
    /// Unique platform window handle representation.
    pub id: TargetWindowId,
    /// Human-readable window title.
    pub title: String,
    /// Process executable name, if available.
    pub process_name: String,
}

/// Execution target classification enforcing Fail-Closed native confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TargetKind {
    /// Safe built-in virtual sandbox target (default on startup).
    #[default]
    VirtualSandbox,
    /// Real OS window requiring explicit user confirmation before arming.
    NativeWindow {
        /// Platform window identifier.
        id: TargetWindowId,
        /// Window title displayed to the user.
        title: String,
    },
}

/// Canonical logical key code normalized across OS keyboard layouts and IME states.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyCode(String);

impl KeyCode {
    /// Creates a normalized uppercase key code.
    ///
    /// # Errors
    /// Returns [`AbiError::InvalidInput`] if `raw` is empty or whitespace-only.
    pub fn new(raw: impl AsRef<str>) -> Result<Self, AbiError> {
        let normalized = raw.as_ref().trim().to_ascii_uppercase();
        if normalized.is_empty() {
            return Err(AbiError::InvalidInput(
                "key code must not be empty".to_string(),
            ));
        }
        Ok(Self(normalized))
    }

    /// Returns the normalized uppercase key string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Global OS keyboard event captured across windows (even while minimized to tray).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalInputEvent {
    /// Global `CAPS_LOCK` toggle key pressed.
    CapsLockPressed,
    /// Global `PAUSE` emergency kill-switch pressed (highest priority).
    PauseKillSwitchPressed,
    /// Non-injected physical human keystroke detected.
    HumanPhysicalInput {
        /// Resolved logical key code, if available.
        key: Option<KeyCode>,
    },
}

/// Atomic input action dispatched through `InputOutputPort`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    /// Press and hold a normalized key.
    KeyDown(KeyCode),
    /// Release a normalized key.
    KeyUp(KeyCode),
    /// Atomically release all currently held synthetic keys.
    ReleaseAllKeys,
}

/// Proposed or active automation rule mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMapping {
    /// Unique rule identifier within a project.
    pub id: String,
    /// Trigger key or cadence label.
    pub trigger: KeyCode,
    /// Target output key to emit.
    pub output: KeyCode,
    /// Minimum interval between emissions in milliseconds.
    pub min_interval_ms: u64,
    /// Maximum interval between emissions in milliseconds.
    pub max_interval_ms: u64,
}

/// Request sent to `LlmMappingPort` to translate natural language into structured rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmMappingRequest {
    prompt: String,
    max_tokens: u32,
}

impl LlmMappingRequest {
    /// Constructs a validated LLM mapping request enforcing `max_tokens >= MIN_LLM_MAX_TOKENS`.
    ///
    /// # Errors
    /// Returns [`LlmError::InvalidRequest`] if the prompt is empty or `max_tokens < 4096`.
    pub fn new(prompt: impl Into<String>, max_tokens: u32) -> Result<Self, LlmError> {
        let cleaned = prompt.into().trim().to_string();
        if cleaned.is_empty() {
            return Err(LlmError::InvalidRequest(
                "prompt must not be empty".to_string(),
            ));
        }
        if max_tokens < MIN_LLM_MAX_TOKENS {
            return Err(LlmError::InvalidRequest(format!(
                "max_tokens ({max_tokens}) must be at least {MIN_LLM_MAX_TOKENS}"
            )));
        }
        Ok(Self {
            prompt: cleaned,
            max_tokens,
        })
    }

    /// Returns the sanitized user prompt.
    #[must_use]
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// Returns the validated token budget.
    #[must_use]
    pub const fn max_tokens(&self) -> u32 {
        self.max_tokens
    }
}

/// Structured rule proposal returned by `LlmMappingPort` (unapplied until user approves).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmMappingProposal {
    /// Human-readable summary of proposed rules.
    pub summary: String,
    /// Candidate rule mappings awaiting explicit user approval.
    pub rules: Vec<RuleMapping>,
}

/// Validated storage key for `SecureStoragePort`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StorageKey(String);

impl StorageKey {
    /// Creates a validated storage key rejecting empty strings and path traversal segments.
    ///
    /// # Errors
    /// Returns [`StorageError::InvalidKey`] if empty or containing `..`, `/`, or `\`.
    pub fn new(raw: impl Into<String>) -> Result<Self, StorageError> {
        let key = raw.into().trim().to_string();
        if key.is_empty() || key.contains("..") || key.contains('/') || key.contains('\\') {
            return Err(StorageError::InvalidKey(
                "storage key must be non-empty and free of path separators".to_string(),
            ));
        }
        Ok(Self(key))
    }

    /// Returns the validated key name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Execution authority FSM states matching `docs/STATE_TRANSITION_CONTRACT.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AuthorityState {
    /// Idle / safe disarmed state.
    #[default]
    Disarmed,
    /// Actively authorized to dispatch inputs to confirmed target.
    Armed,
    /// Temporary debounce while yielding control back to a physical human input.
    HumanTakeoverDebounce,
    /// Fail-Closed halt triggered by integrity circuit breaker.
    CircuitBroken,
}

/// Security-relevant event reported to `AuditGatePort`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditEvent {
    /// Authority FSM state transition attempt.
    AuthorityTransition {
        /// Prior state.
        from: AuthorityState,
        /// Target state.
        to: AuthorityState,
        /// Human-readable reason.
        reason: String,
        /// Monotonic timestamp.
        at: MonotonicMs,
    },
    /// Synthetic input dispatch attempt.
    InputDispatched {
        /// Target classification.
        target: TargetKind,
        /// Action sent.
        action: InputAction,
        /// Monotonic timestamp.
        at: MonotonicMs,
    },
    /// Emergency `PAUSE` kill-switch invocation.
    EmergencyKillSwitch {
        /// Monotonic timestamp.
        at: MonotonicMs,
    },
}

/// Decision returned by the Governance Kernel Oracle (`AuditGatePort`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateVerdict {
    /// Kernel permits the operation.
    Allow,
    /// Kernel denies the operation (caller MUST fail closed).
    Deny {
        /// Explanation for why the gate denied execution.
        reason: String,
    },
}

/// Unified ABI error type for I/O and validation failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiError {
    /// Caller provided malformed input.
    InvalidInput(String),
    /// Native target window is not focused; dispatch blocked Fail-Closed.
    FocusLost,
    /// Native target execution was not explicitly confirmed by the user.
    TargetUnconfirmed,
    /// Underlying OS adapter failure.
    AdapterFailure(String),
}

impl fmt::Display for AbiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::FocusLost => write!(f, "target window focus lost"),
            Self::TargetUnconfirmed => write!(f, "native target execution not confirmed"),
            Self::AdapterFailure(msg) => write!(f, "adapter failure: {msg}"),
        }
    }
}

impl std::error::Error for AbiError {}

/// Errors returned by `LlmMappingPort`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmError {
    /// Request violated ABI preconditions (e.g. `max_tokens < 4096`).
    InvalidRequest(String),
    /// Model hit output token limit (`finish_reason == "length"`).
    TruncatedOutput,
    /// Response could not be parsed into valid rule schema.
    InvalidSchema(String),
    /// Network or endpoint failure.
    Transport(String),
    /// Missing or rejected API credential.
    Unauthorized,
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(msg) => write!(f, "invalid LLM request: {msg}"),
            Self::TruncatedOutput => {
                write!(f, "LLM output truncated (finish_reason == length)")
            }
            Self::InvalidSchema(msg) => write!(f, "invalid LLM schema: {msg}"),
            Self::Transport(msg) => write!(f, "LLM transport error: {msg}"),
            Self::Unauthorized => write!(f, "LLM credential unauthorized"),
        }
    }
}

impl std::error::Error for LlmError {}

/// Errors returned by `SecureStoragePort`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    /// Storage key violated naming/path-safety rules.
    InvalidKey(String),
    /// Requested key does not exist.
    NotFound,
    /// OS permission or ACL enforcement failure.
    PermissionDenied(String),
    /// Stored payload failed integrity verification.
    IntegrityFailure(String),
    /// Underlying storage I/O failure.
    IoFailure(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey(msg) => write!(f, "invalid storage key: {msg}"),
            Self::NotFound => write!(f, "storage key not found"),
            Self::PermissionDenied(msg) => write!(f, "storage permission denied: {msg}"),
            Self::IntegrityFailure(msg) => write!(f, "storage integrity failure: {msg}"),
            Self::IoFailure(msg) => write!(f, "storage I/O failure: {msg}"),
        }
    }
}

impl std::error::Error for StorageError {}

/// Syscall Port 1: Monotonic clock and deterministic wait abstraction.
pub trait ClockPort {
    /// Returns the current monotonic timestamp in milliseconds.
    fn now_ms(&self) -> MonotonicMs;

    /// Waits for `duration_ms` milliseconds.
    fn sleep_ms(&mut self, duration_ms: u64);
}

/// Syscall Port 2: Window enumeration, focus verification, and atomic input dispatch.
pub trait InputOutputPort {
    /// Enumerates visible candidate target windows.
    ///
    /// # Errors
    /// Returns [`AbiError::AdapterFailure`] if OS enumeration fails.
    fn list_windows(&self) -> Result<Vec<TargetWindowInfo>, AbiError>;

    /// Returns `true` if `target` is currently safe to receive input
    /// (always `true` for `VirtualSandbox`; foreground check for `NativeWindow`).
    ///
    /// # Errors
    /// Returns [`AbiError::AdapterFailure`] if foreground inspection fails.
    fn is_target_focused(&self, target: &TargetKind) -> Result<bool, AbiError>;

    /// Dispatches a single input action to `target`.
    ///
    /// # Errors
    /// Must return [`AbiError::FocusLost`] if `target` is a `NativeWindow` and not focused.
    fn dispatch(&mut self, target: &TargetKind, action: InputAction) -> Result<(), AbiError>;

    /// Drains pending global keyboard hook events (`CAPS_LOCK`, `PAUSE`, human input).
    ///
    /// # Errors
    /// Returns [`AbiError::AdapterFailure`] if OS hook polling fails.
    fn drain_global_events(&mut self) -> Result<Vec<GlobalInputEvent>, AbiError>;

    /// Unconditionally releases all held synthetic keys (kill-switch path).
    ///
    /// # Errors
    /// Returns [`AbiError::AdapterFailure`] only if OS key-up injection fails.
    fn emergency_release_all(&mut self) -> Result<(), AbiError>;
}

/// Syscall Port 3: Natural-language rule mapping via external LLM provider.
pub trait LlmMappingPort {
    /// Proposes structured rule mappings without automatically applying them.
    ///
    /// # Errors
    /// Returns [`LlmError::TruncatedOutput`] on truncated output or other [`LlmError`] variants.
    fn propose_rules(&self, req: &LlmMappingRequest) -> Result<LlmMappingProposal, LlmError>;
}

/// Syscall Port 4: Atomic, permission-hardened storage for projects and credentials.
pub trait SecureStoragePort {
    /// Reads raw bytes stored under `key`.
    ///
    /// # Errors
    /// Returns [`StorageError::NotFound`] if missing or another [`StorageError`].
    fn read_bytes(&self, key: &StorageKey) -> Result<Vec<u8>, StorageError>;

    /// Atomically writes `bytes` under `key` with least-privilege permissions.
    ///
    /// # Errors
    /// Returns [`StorageError`] on permission or I/O failure.
    fn write_bytes_atomic(&mut self, key: &StorageKey, bytes: &[u8]) -> Result<(), StorageError>;

    /// Deletes the entry at `key`.
    ///
    /// # Errors
    /// Returns [`StorageError::NotFound`] if missing.
    fn delete(&mut self, key: &StorageKey) -> Result<(), StorageError>;
}

/// Syscall Port 5: Governance Kernel Oracle audit & fail-closed gate interface.
pub trait AuditGatePort {
    /// Records a security-relevant event and returns the kernel's `Allow` or `Deny` verdict.
    fn record_and_evaluate(&mut self, event: AuditEvent) -> GateVerdict;
}
