//! USB CDC transport framing and fail-closed USB HID controller adapter.

use crate::authority::{ArmedStep, ControlAuthority};
use crate::hid_usage::{chord_usage, HidKeyUsage};
use crate::integrity::CircuitBreaker;
use crate::motor::{HabitCalibration, HumanMotorEngine};
use crate::rules::normalize_key_name;
use crate::win32_io::{precise_sleep, ActionKind, ControllerAdapter, IoError, KinematicAction, MouseButton};
use std::collections::VecDeque;
#[cfg(feature = "hardware-hid")]
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(feature = "hardware-hid")]
use std::time::Instant;
use thiserror::Error;

pub const MAX_LINK_LATENCY: Duration = Duration::from_millis(50);
pub const DEFAULT_MAX_HOLD_MS: u16 = 1200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum HidOpcode {
    Ping = 0x01,
    KeyDown = 0x10,
    KeyUp = 0x11,
    MouseRelative = 0x20,
    EmergencyReleaseAll = 0xFF,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FrameError {
    #[error("COBS frame is empty or malformed")]
    InvalidCobs,
    #[error("frame is shorter than opcode and CRC")]
    FrameTooShort,
    #[error("CRC-16/CCITT mismatch")]
    CrcMismatch,
    #[error("serial response opcode or status is invalid")]
    InvalidResponse,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TransportError {
    #[error("serial link timed out")]
    Timeout,
    #[error("serial device disconnected: {0}")]
    Disconnected(String),
}

pub trait SerialTransport: Send + Sync {
    fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError>;
    fn is_connected(&self) -> bool;
}

pub fn crc16_ccitt(bytes: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for byte in bytes {
        crc ^= (*byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

pub fn encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(payload.len() + 3);
    raw.push(opcode);
    raw.extend_from_slice(payload);
    raw.extend_from_slice(&crc16_ccitt(&raw).to_le_bytes());
    let mut encoded = cobs_encode(&raw);
    encoded.push(0);
    encoded
}

pub fn decode_frame(frame: &[u8]) -> Result<(u8, Vec<u8>), FrameError> {
    let encoded = frame.strip_suffix(&[0]).unwrap_or(frame);
    let raw = cobs_decode(encoded)?;
    if raw.len() < 3 {
        return Err(FrameError::FrameTooShort);
    }
    let crc_offset = raw.len() - 2;
    let expected = u16::from_le_bytes([raw[crc_offset], raw[crc_offset + 1]]);
    if crc16_ccitt(&raw[..crc_offset]) != expected {
        return Err(FrameError::CrcMismatch);
    }
    Ok((raw[0], raw[1..crc_offset].to_vec()))
}

fn cobs_encode(input: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(input.len() + input.len() / 254 + 1);
    let mut code_index = 0usize;
    output.push(0);
    let mut code = 1u8;
    for byte in input {
        if *byte == 0 {
            output[code_index] = code;
            code_index = output.len();
            output.push(0);
            code = 1;
        } else {
            output.push(*byte);
            code = code.wrapping_add(1);
            if code == 0xFF {
                output[code_index] = code;
                code_index = output.len();
                output.push(0);
                code = 1;
            }
        }
    }
    output[code_index] = code;
    output
}

fn cobs_decode(input: &[u8]) -> Result<Vec<u8>, FrameError> {
    if input.is_empty() {
        return Err(FrameError::InvalidCobs);
    }
    let mut output = Vec::with_capacity(input.len());
    let mut index = 0usize;
    while index < input.len() {
        let code = input[index] as usize;
        if code == 0 || index + code > input.len() + 1 {
            return Err(FrameError::InvalidCobs);
        }
        index += 1;
        let data_end = index + code - 1;
        if data_end > input.len() {
            return Err(FrameError::InvalidCobs);
        }
        output.extend_from_slice(&input[index..data_end]);
        index = data_end;
        if code < 0xFF && index < input.len() {
            output.push(0);
        }
    }
    Ok(output)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidLinkStatus {
    pub connected: bool,
    pub detail: String,
}

pub struct SerialHidControllerAdapter {
    transport: Arc<dyn SerialTransport>,
    authority: ControlAuthority,
    breaker: CircuitBreaker,
    connected: AtomicBool,
    status_detail: Mutex<String>,
    #[allow(dead_code)]
    max_hold_ms: u16,
    motor: Arc<Mutex<HumanMotorEngine>>,
}

impl SerialHidControllerAdapter {
    pub fn new<T: SerialTransport + 'static>(
        transport: T,
        authority: ControlAuthority,
        breaker: CircuitBreaker,
    ) -> Self {
        Self::with_motor(
            transport,
            authority,
            breaker,
            Arc::new(Mutex::new(HumanMotorEngine::new(
                HabitCalibration::default(),
                17,
            ))),
        )
    }

    pub fn with_motor<T: SerialTransport + 'static>(
        transport: T,
        authority: ControlAuthority,
        breaker: CircuitBreaker,
        motor: Arc<Mutex<HumanMotorEngine>>,
    ) -> Self {
        Self::from_shared_with_motor(Arc::new(transport), authority, breaker, motor)
    }

    pub fn from_shared(
        transport: Arc<dyn SerialTransport>,
        authority: ControlAuthority,
        breaker: CircuitBreaker,
    ) -> Self {
        Self::from_shared_with_motor(
            transport,
            authority,
            breaker,
            Arc::new(Mutex::new(HumanMotorEngine::new(
                HabitCalibration::default(),
                17,
            ))),
        )
    }

    pub fn from_shared_with_motor(
        transport: Arc<dyn SerialTransport>,
        authority: ControlAuthority,
        breaker: CircuitBreaker,
        motor: Arc<Mutex<HumanMotorEngine>>,
    ) -> Self {
        let connected = transport.is_connected();
        Self {
            transport,
            authority,
            breaker,
            connected: AtomicBool::new(connected),
            status_detail: Mutex::new(
                if connected {
                    "Connected"
                } else {
                    "Disconnected"
                }
                .into(),
            ),
            max_hold_ms: DEFAULT_MAX_HOLD_MS,
            motor,
        }
    }

    pub fn status(&self) -> HidLinkStatus {
        HidLinkStatus {
            connected: self.connected.load(Ordering::Acquire),
            detail: self
                .status_detail
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }

    pub fn ping(&self) -> Result<(), IoError> {
        self.transact(HidOpcode::Ping, &[]).map(|_| ())
    }

    pub fn key_down(&self, usage: HidKeyUsage, max_hold_ms: u16) -> Result<(), IoError> {
        let mut payload = Vec::with_capacity(5);
        payload.extend_from_slice(&usage.usage_id.to_le_bytes());
        payload.push(usage.modifier_mask);
        payload.extend_from_slice(&max_hold_ms.to_le_bytes());
        self.transact(HidOpcode::KeyDown, &payload).map(|_| ())
    }

    pub fn key_up(&self, usage: HidKeyUsage) -> Result<(), IoError> {
        let mut payload = Vec::with_capacity(3);
        payload.extend_from_slice(&usage.usage_id.to_le_bytes());
        payload.push(usage.modifier_mask);
        self.transact(HidOpcode::KeyUp, &payload).map(|_| ())
    }

    pub fn mouse_relative(&self, dx: i16, dy: i16, buttons: u8, wheel: i8) -> Result<(), IoError> {
        let mut payload = Vec::with_capacity(6);
        payload.extend_from_slice(&dx.to_le_bytes());
        payload.extend_from_slice(&dy.to_le_bytes());
        payload.push(buttons);
        payload.push(wheel as u8);
        self.transact(HidOpcode::MouseRelative, &payload)
            .map(|_| ())
    }

    pub fn emergency_release_all(&self) -> Result<(), IoError> {
        self.transact(HidOpcode::EmergencyReleaseAll, &[])
            .map(|_| ())
    }

    fn transact(&self, opcode: HidOpcode, payload: &[u8]) -> Result<Vec<u8>, IoError> {
        if !self.transport.is_connected() {
            return Err(self.fail_link("serial device is disconnected"));
        }
        let request = encode_frame(opcode as u8, payload);
        let response = match self.transport.exchange(&request, MAX_LINK_LATENCY) {
            Ok(response) => response,
            Err(error) => return Err(self.fail_link(&error.to_string())),
        };
        if response.len() > MAX_LINK_LATENCY.as_millis() as usize * 16
            || self.validate_response(opcode, &response).is_err()
        {
            return Err(self.fail_link("invalid or corrupt serial response"));
        }
        self.connected.store(true, Ordering::Release);
        *self.status_detail.lock().unwrap_or_else(|e| e.into_inner()) = "Connected".into();
        let (_, body) =
            decode_frame(&response).map_err(|error| self.fail_link(&error.to_string()))?;
        Ok(body.get(1..).unwrap_or_default().to_vec())
    }

    fn validate_response(&self, opcode: HidOpcode, response: &[u8]) -> Result<(), FrameError> {
        let (response_opcode, payload) = decode_frame(response)?;
        if response_opcode != (opcode as u8 | 0x80) || payload.first() != Some(&0) {
            return Err(FrameError::InvalidResponse);
        }
        Ok(())
    }

    fn fail_link(&self, reason: &str) -> IoError {
        let was_connected = self.connected.swap(false, Ordering::AcqRel);
        let detail = format!("USB HID link lost: {reason}");
        *self.status_detail.lock().unwrap_or_else(|e| e.into_inner()) = detail.clone();
        self.authority.fail_closed();
        self.breaker.trip(detail.clone());
        if was_connected {
            let emergency = encode_frame(HidOpcode::EmergencyReleaseAll as u8, &[]);
            let _ = self.transport.exchange(&emergency, Duration::from_millis(10));
        }
        IoError::HardwareLinkLost(detail)
    }

    fn dispatch_chord(&self, raw: &str, dwell: Duration, step: &ArmedStep) -> Result<(), IoError> {
        let canonical = normalize_key_name(raw)?;
        let usage = chord_usage(&canonical)
            .map_err(|error| IoError::HardwareLinkLost(error.to_string()))?;
        let hold_ms = ((dwell.as_millis() as u64).saturating_add(250)).clamp(300, 5000) as u16;
        let modifiers_only = HidKeyUsage {
            usage_page: usage.main_key.usage_page,
            usage_id: 0,
            modifier_mask: usage.modifier_mask,
        };
        if usage.main_key.usage_id == 0 && usage.modifier_mask != 0 {
            self.key_down(modifiers_only, hold_ms)?;
            precise_sleep(dwell);
            let release_mod = self.key_up(modifiers_only);
            step.assert_current()?;
            release_mod?;
            return Ok(());
        }
        let main_with_modifiers = HidKeyUsage {
            modifier_mask: usage.modifier_mask,
            ..usage.main_key
        };
        if !usage.modifier_mask.eq(&0) {
            self.key_down(modifiers_only, hold_ms)?;
            if let Err(error) = step.assert_current() {
                let _ = self.emergency_release_all();
                return Err(error.into());
            }
            precise_sleep(Duration::from_millis(stagger_ms(12, 35)));
            if let Err(error) = step.assert_current() {
                let _ = self.emergency_release_all();
                return Err(error.into());
            }
        }
        if let Err(error) = self.key_down(main_with_modifiers, hold_ms) {
            let _ = self.emergency_release_all();
            return Err(error);
        }
        precise_sleep(dwell);
        let release_main = self.key_up(main_with_modifiers);
        if !usage.modifier_mask.eq(&0) {
            precise_sleep(Duration::from_millis(stagger_ms(10, 28)));
            let release_modifiers = self.key_up(modifiers_only);
            if release_main.is_err() || release_modifiers.is_err() {
                let _ = self.emergency_release_all();
            }
            step.assert_current()?;
            release_main?;
            release_modifiers?;
        } else {
            step.assert_current()?;
            release_main?;
        }
        Ok(())
    }

    fn dispatch_mouse_plan(
        &self,
        dx: i32,
        dy: i32,
        target_width_px: f64,
        step: &ArmedStep,
    ) -> Result<(), IoError> {
        let plan = self
            .motor
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .plan_mouse_movement(dx, dy, target_width_px, 96.0)
            .map_err(|_error| IoError::InvalidPointerTarget)?;
        for movement in plan {
            step.assert_current()?;
            let t0 = std::time::Instant::now();
            self.send_mouse_delta(movement.dx, movement.dy, step)?;
            let budget = Duration::from_millis(movement.dt_ms as u64);
            if let Some(remaining) = budget.checked_sub(t0.elapsed()) {
                precise_sleep(remaining);
            }
        }
        step.assert_current()?;
        Ok(())
    }

    fn send_mouse_delta(&self, mut dx: i32, mut dy: i32, step: &ArmedStep) -> Result<(), IoError> {
        while dx != 0 || dy != 0 {
            step.assert_current()?;
            let chunk_x = dx.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let chunk_y = dy.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            self.mouse_relative(chunk_x, chunk_y, 0, 0)?;
            dx -= chunk_x as i32;
            dy -= chunk_y as i32;
        }
        Ok(())
    }
}

impl ControllerAdapter for SerialHidControllerAdapter {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        action.validate()?;
        step.assert_current()?;
        match action.kind {
            ActionKind::Wait => {
                precise_sleep(Duration::from_secs_f64(action.dwell_duration));
                step.assert_current()?;
            }
            ActionKind::Pointer => {
                match &action.pointer_target {
                    Some(crate::win32_io::PointerTarget::Relative {
                        dx,
                        dy,
                        target_width_px,
                    }) => self.dispatch_mouse_plan(*dx, *dy, *target_width_px, step)?,
                    Some(_) => return Err(IoError::InvalidPointerTarget),
                    None => self.dispatch_mouse_plan(
                        action.pointer_delta.0,
                        action.pointer_delta.1,
                        8.0,
                        step,
                    )?,
                }
            }
            ActionKind::Key => {
                let raw = action.key.as_deref().ok_or(IoError::MissingKey)?;
                self.dispatch_chord(raw, Duration::from_secs_f64(action.dwell_duration), step)?;
            }
            ActionKind::Click => {
                match &action.pointer_target {
                    Some(crate::win32_io::PointerTarget::Relative {
                        dx,
                        dy,
                        target_width_px,
                    }) => self.dispatch_mouse_plan(*dx, *dy, *target_width_px, step)?,
                    Some(_) => return Err(IoError::InvalidPointerTarget),
                    None => {
                        let transfer_ms = self
                            .motor
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .hand_transfer_to_mouse_ms();
                        if transfer_ms > 0 {
                            precise_sleep(Duration::from_millis(transfer_ms as u64));
                        }
                    }
                }
                let click_dwell_ms = self
                    .motor
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .sample_mouse_click_dwell_ms();
                step.assert_current()?;
                let btn_mask = match action.mouse_button.unwrap_or_default() {
                    MouseButton::Left => 0x01,
                    MouseButton::Right => 0x02,
                    MouseButton::Middle => 0x04,
                };
                self.mouse_relative(0, 0, btn_mask, 0)?;
                precise_sleep(Duration::from_millis(click_dwell_ms as u64));
                let release_res = self.mouse_relative(0, 0, 0, 0);
                step.assert_current()?;
                release_res?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub enum MockReply {
    Ack,
    Raw(Vec<u8>),
    Timeout,
    Disconnect,
}

#[derive(Default)]
pub struct MockSerialTransport {
    connected: AtomicBool,
    requests: Mutex<Vec<Vec<u8>>>,
    replies: Mutex<VecDeque<MockReply>>,
}

impl MockSerialTransport {
    pub fn new() -> Self {
        Self {
            connected: AtomicBool::new(true),
            ..Self::default()
        }
    }

    pub fn queue_reply(&self, reply: MockReply) {
        self.replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(reply);
    }

    pub fn requests(&self) -> Vec<Vec<u8>> {
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl SerialTransport for MockSerialTransport {
    fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(frame.to_vec());
        if !self.is_connected() {
            return Err(TransportError::Disconnected("mock transport closed".into()));
        }
        match self
            .replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
        {
            Some(MockReply::Ack) | None => {
                let (opcode, _) = decode_frame(frame)
                    .map_err(|error| TransportError::Disconnected(error.to_string()))?;
                Ok(encode_frame(opcode | 0x80, &[0]))
            }
            Some(MockReply::Raw(bytes)) => Ok(bytes),
            Some(MockReply::Timeout) => {
                std::thread::sleep(timeout);
                Err(TransportError::Timeout)
            }
            Some(MockReply::Disconnect) => {
                self.connected.store(false, Ordering::Release);
                Err(TransportError::Disconnected("mock disconnect".into()))
            }
        }
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }
}

#[cfg(feature = "hardware-hid")]
pub struct SerialPortTransport {
    port: Mutex<Box<dyn serialport::SerialPort>>,
    alive: AtomicBool,
}

#[cfg(feature = "hardware-hid")]
impl SerialPortTransport {
    pub fn open(port_name: &str, baud_rate: u32) -> Result<Self, String> {
        let port = serialport::new(port_name, baud_rate)
            .timeout(MAX_LINK_LATENCY)
            .open()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            port: Mutex::new(port),
            alive: AtomicBool::new(true),
        })
    }
}

#[cfg(feature = "hardware-hid")]
impl SerialTransport for SerialPortTransport {
    fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
        let started = Instant::now();
        let mut port = self.port.lock().unwrap_or_else(|e| e.into_inner());
        if !self.alive.load(Ordering::Acquire) {
            return Err(TransportError::Disconnected("serial link previously lost".into()));
        }
        port.write_all(frame)
            .and_then(|_| port.flush())
            .map_err(|error| {
                self.alive.store(false, Ordering::Release);
                TransportError::Disconnected(error.to_string())
            })?;
        let mut response = Vec::with_capacity(32);
        let mut byte = [0u8; 1];
        loop {
            if started.elapsed() >= timeout {
                return Err(TransportError::Timeout);
            }
            match port.read(&mut byte) {
                Ok(1) => {
                    response.push(byte[0]);
                    if byte[0] == 0 {
                        return Ok(response);
                    }
                    if response.len() > 512 {
                        self.alive.store(false, Ordering::Release);
                        return Err(TransportError::Disconnected(
                            "response frame exceeds 512 bytes".into(),
                        ));
                    }
                }
                Ok(0) => {
                    self.alive.store(false, Ordering::Release);
                    return Err(TransportError::Disconnected("serial EOF".into()));
                }
                Ok(_) => return Err(TransportError::Timeout),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Err(TransportError::Timeout);
                }
                Err(error) => {
                    self.alive.store(false, Ordering::Release);
                    return Err(TransportError::Disconnected(error.to_string()));
                }
            }
        }
    }

    fn is_connected(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

#[cfg(feature = "hardware-hid")]
pub fn available_usb_serial_ports() -> Vec<(String, u16, u16)> {
    serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|port| match port.port_type {
            serialport::SerialPortType::UsbPort(usb) => Some((port.port_name, usb.vid, usb.pid)),
            _ => None,
        })
        .collect()
}

fn stagger_ms(minimum: u64, maximum: u64) -> u64 {
    let ticks = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as u64;
    minimum + ticks % (maximum - minimum + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::{AuthorityState, ControlAuthority};
    use crate::hid_usage::key_usage;
    use crate::win32_io::{ActionKind, KinematicAction};

    #[test]
    fn cobs_crc_frame_roundtrips_binary_payload_and_rejects_corruption() {
        assert_eq!(crc16_ccitt(b"123456789"), 0x29B1);
        let frame = encode_frame(HidOpcode::KeyDown as u8, &[0, 0x10, 0, 0xFF]);
        let (opcode, payload) = decode_frame(&frame).unwrap();
        assert_eq!(opcode, HidOpcode::KeyDown as u8);
        assert_eq!(payload, [0, 0x10, 0, 0xFF]);

        let mut raw = cobs_decode(frame.strip_suffix(&[0]).unwrap()).unwrap();
        let crc_index = raw.len() - 1;
        raw[crc_index] ^= 0x01;
        let mut corrupt = cobs_encode(&raw);
        corrupt.push(0);
        assert_eq!(decode_frame(&corrupt), Err(FrameError::CrcMismatch));
    }

    #[test]
    fn mock_transport_records_watchdog_keydown_and_release_frames() {
        let transport = MockSerialTransport::new();
        let transport = Arc::new(transport);
        let erased_transport: Arc<dyn SerialTransport> = transport.clone();
        let adapter = SerialHidControllerAdapter::from_shared(
            erased_transport,
            ControlAuthority::new(),
            CircuitBreaker::new(),
        );
        let usage = key_usage("A").unwrap();
        adapter.key_down(usage, 450).unwrap();
        adapter.key_up(usage).unwrap();
        let requests = transport.requests();
        let (_, down) = decode_frame(&requests[0]).unwrap();
        assert_eq!(down, [0x04, 0, 0, 0xC2, 0x01]);
        let (up_opcode, up) = decode_frame(&requests[1]).unwrap();
        assert_eq!(up_opcode, HidOpcode::KeyUp as u8);
        assert_eq!(up, [0x04, 0, 0]);
    }

    #[test]
    fn timeout_crc_error_and_disconnect_fail_closed_and_trip_breaker() {
        let mut bad_crc = encode_frame(HidOpcode::Ping as u8 | 0x80, &[0]);
        let mut raw = cobs_decode(bad_crc.strip_suffix(&[0]).unwrap()).unwrap();
        let crc_index = raw.len() - 1;
        raw[crc_index] ^= 1;
        bad_crc = cobs_encode(&raw);
        bad_crc.push(0);
        for reply in [
            MockReply::Timeout,
            MockReply::Raw(bad_crc),
            MockReply::Disconnect,
        ] {
            let authority = ControlAuthority::new();
            authority.arm().unwrap();
            let breaker = CircuitBreaker::new();
            let transport = Arc::new(MockSerialTransport::new());
            transport.queue_reply(reply);
            let adapter = SerialHidControllerAdapter::from_shared(
                transport,
                authority.clone(),
                breaker.clone(),
            );
            assert!(matches!(adapter.ping(), Err(IoError::HardwareLinkLost(_))));
            assert_eq!(authority.state(), AuthorityState::Disarmed);
            assert!(breaker.is_tripped());
        }
    }

    #[test]
    fn dispatch_requires_current_authority_and_sends_a_key_report() {
        let authority = ControlAuthority::new();
        authority.arm().unwrap();
        let step = authority.begin_authorized_step().unwrap().unwrap();
        let transport = Arc::new(MockSerialTransport::new());
        let erased_transport: Arc<dyn SerialTransport> = transport.clone();
        let adapter = SerialHidControllerAdapter::from_shared(
            erased_transport,
            authority,
            CircuitBreaker::new(),
        );
        let action = KinematicAction {
            action_id: "BATTERY".into(),
            kind: ActionKind::Key,
            key: Some("d".into()),
            dwell_duration: 0.0,
            inter_action_delay: 0.0,
            pointer_delta: (0, 0),
            pointer_target: None,
            mouse_button: None,
        };
        adapter.dispatch(&action, &step).unwrap();
        assert_eq!(transport.requests().len(), 2);
    }

    #[test]
    fn mock_hid_mouse_path_uses_fitts_steps_and_preserves_exact_delta() {
        let authority = ControlAuthority::new();
        authority.arm().unwrap();
        let step = authority.begin_authorized_step().unwrap().unwrap();
        let transport = Arc::new(MockSerialTransport::new());
        let erased_transport: Arc<dyn SerialTransport> = transport.clone();
        let motor = Arc::new(Mutex::new(HumanMotorEngine::new(
            HabitCalibration::default(),
            31,
        )));
        let adapter = SerialHidControllerAdapter::from_shared_with_motor(
            erased_transport,
            authority,
            CircuitBreaker::new(),
            motor,
        );
        let action = KinematicAction {
            action_id: "POINTER".into(),
            kind: ActionKind::Pointer,
            key: None,
            dwell_duration: 0.0,
            inter_action_delay: 0.0,
            pointer_delta: (8, 3),
            pointer_target: None,
            mouse_button: None,
        };
        adapter.dispatch(&action, &step).unwrap();
        let reports: Vec<_> = transport
            .requests()
            .iter()
            .filter_map(|frame| {
                let (opcode, payload) = decode_frame(frame).unwrap();
                (opcode == HidOpcode::MouseRelative as u8).then_some(payload)
            })
            .collect();
        assert!(reports.len() > 1);
        let total_x: i32 = reports
            .iter()
            .map(|payload| i16::from_le_bytes([payload[0], payload[1]]) as i32)
            .sum();
        let total_y: i32 = reports
            .iter()
            .map(|payload| i16::from_le_bytes([payload[2], payload[3]]) as i32)
            .sum();
        assert_eq!((total_x, total_y), (8, 3));
    }

    #[test]
    fn chord_maintains_modifier_mask_and_dynamic_watchdog_hold_ms() {
        let authority = ControlAuthority::new();
        authority.arm().unwrap();
        let step = authority.begin_authorized_step().unwrap().unwrap();
        let transport = Arc::new(MockSerialTransport::new());
        let erased_transport: Arc<dyn SerialTransport> = transport.clone();
        let adapter = SerialHidControllerAdapter::from_shared(
            erased_transport,
            authority,
            CircuitBreaker::new(),
        );
        let action = KinematicAction {
            action_id: "CHORD_HOLD".into(),
            kind: ActionKind::Key,
            key: Some("CTRL+S".into()),
            dwell_duration: 1.5,
            inter_action_delay: 0.0,
            pointer_delta: (0, 0),
            pointer_target: None,
            mouse_button: None,
        };
        adapter.dispatch(&action, &step).unwrap();

        let key_downs: Vec<_> = transport
            .requests()
            .iter()
            .filter_map(|frame| {
                let (opcode, payload) = decode_frame(frame).unwrap();
                (opcode == HidOpcode::KeyDown as u8).then_some(payload)
            })
            .collect();
        assert_eq!(key_downs.len(), 2);
        // Both modifier-only and main-key KEY_DOWN carry dynamic hold_ms = 1500 + 250 = 1750ms
        assert_eq!(u16::from_le_bytes([key_downs[0][3], key_downs[0][4]]), 1750);
        assert_eq!(u16::from_le_bytes([key_downs[1][3], key_downs[1][4]]), 1750);
        // Main key ('s' -> usage 0x16) preserves modifier_mask == 0x01 (LCTRL)
        assert_eq!(key_downs[1][0], 0x16);
        assert_eq!(key_downs[1][2], 0x01);
    }

    #[test]
    fn click_sends_button_down_and_release_hid_reports() {
        let authority = ControlAuthority::new();
        authority.arm().unwrap();
        let step = authority.begin_authorized_step().unwrap().unwrap();
        let transport = Arc::new(MockSerialTransport::new());
        let erased_transport: Arc<dyn SerialTransport> = transport.clone();
        let adapter = SerialHidControllerAdapter::from_shared(
            erased_transport,
            authority,
            CircuitBreaker::new(),
        );
        let action = KinematicAction {
            action_id: "CLICK".into(),
            kind: ActionKind::Click,
            key: None,
            dwell_duration: 0.0,
            inter_action_delay: 0.0,
            pointer_delta: (0, 0),
            pointer_target: Some(crate::win32_io::PointerTarget::Relative {
                dx: 0,
                dy: 0,
                target_width_px: 12.0,
            }),
            mouse_button: Some(MouseButton::Left),
        };
        adapter.dispatch(&action, &step).unwrap();
        let mouse_reports: Vec<_> = transport
            .requests()
            .iter()
            .filter_map(|frame| {
                let (opcode, payload) = decode_frame(frame).unwrap();
                (opcode == HidOpcode::MouseRelative as u8).then_some(payload)
            })
            .collect();
        assert_eq!(mouse_reports.len(), 2);
        assert_eq!(mouse_reports[0][4], 0x01); // Left down
        assert_eq!(mouse_reports[1][4], 0x00); // Release
    }
}
