//! Isolated production adapters implementing the 5 `wirg-abi` Syscall Ports.

pub mod llm;
pub mod storage;
pub mod win32_io;

use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant};

use wirg_abi::{AuditEvent, AuditGatePort, ClockPort, GateVerdict, MonotonicMs};

/// Production `ClockPort` backed by `std::time::Instant` and `std::thread::sleep`.
#[derive(Debug, Clone)]
pub struct SystemClockAdapter {
    origin: Instant,
}

impl Default for SystemClockAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemClockAdapter {
    /// Creates a monotonic system clock anchored at creation time.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl ClockPort for SystemClockAdapter {
    fn now_ms(&self) -> MonotonicMs {
        let elapsed = u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX);
        MonotonicMs(elapsed)
    }

    fn sleep_ms(&mut self, duration_ms: u64) {
        if duration_ms > 0 {
            thread::sleep(Duration::from_millis(duration_ms));
        }
    }
}

/// Bounded in-memory audit gate adapter representing the Governance Kernel boundary.
#[derive(Debug, Clone)]
pub struct LocalAuditGateAdapter {
    max_events: usize,
    events: VecDeque<AuditEvent>,
    locked_reason: Option<String>,
}

impl Default for LocalAuditGateAdapter {
    fn default() -> Self {
        Self::new(512)
    }
}

impl LocalAuditGateAdapter {
    /// Creates a new audit gate retaining up to `max_events` recent records in memory.
    #[must_use]
    pub const fn new(max_events: usize) -> Self {
        Self {
            max_events,
            events: VecDeque::new(),
            locked_reason: None,
        }
    }

    /// Locks the gate Fail-Closed with an explicit denial reason.
    pub fn set_lock(&mut self, reason: Option<String>) {
        self.locked_reason = reason;
    }

    /// Returns recorded audit events.
    #[must_use]
    pub fn events(&self) -> &VecDeque<AuditEvent> {
        &self.events
    }
}

impl AuditGatePort for LocalAuditGateAdapter {
    fn record_and_evaluate(&mut self, event: AuditEvent) -> GateVerdict {
        if self.max_events > 0 {
            if self.events.len() == self.max_events {
                self.events.pop_front();
            }
            self.events.push_back(event);
        }

        match &self.locked_reason {
            Some(reason) => GateVerdict::Deny {
                reason: reason.clone(),
            },
            None => GateVerdict::Allow,
        }
    }
}
