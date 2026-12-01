//! Raw Input device attribution and Windows `RIDEV_INPUTSINK` listener.

use crate::win32_io::IoError;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawInputDeviceKind {
    Keyboard,
    Mouse,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawInputDeviceInfo {
    pub handle: isize,
    pub device_name: String,
    pub kind: RawInputDeviceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawInputEventKind {
    KeyDown {
        virtual_key: u32,
        scan_code: u32,
        flags: u32,
    },
    MouseButtonDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawInputEvent {
    pub device_handle: isize,
    pub kind: RawInputEventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attribution {
    AdapterOutput,
    HumanInput(Option<u32>),
}

#[derive(Debug, Clone)]
pub struct RawInputGuard {
    adapter_handles: HashSet<isize>,
}

impl RawInputGuard {
    pub fn new(adapter_handles: impl IntoIterator<Item = isize>) -> Result<Self, IoError> {
        let adapter_handles: HashSet<_> = adapter_handles.into_iter().collect();
        if adapter_handles.is_empty() || adapter_handles.contains(&0) {
            return Err(IoError::DeviceAttributionUnavailable(
                "adapter device handle set is empty or invalid".into(),
            ));
        }
        Ok(Self { adapter_handles })
    }

    pub fn for_usb_identity(
        devices: &[RawInputDeviceInfo],
        vendor_id: u16,
        product_id: u16,
    ) -> Result<Self, IoError> {
        let vendor_token = format!("VID_{vendor_id:04X}");
        let product_token = format!("PID_{product_id:04X}");
        let mut keyboards = Vec::new();
        let mut mice = Vec::new();
        for device in devices {
            let path = device.device_name.to_ascii_uppercase();
            if !path.contains(&vendor_token) || !path.contains(&product_token) {
                continue;
            }
            match device.kind {
                RawInputDeviceKind::Keyboard => keyboards.push(device.handle),
                RawInputDeviceKind::Mouse => mice.push(device.handle),
                RawInputDeviceKind::Other => {}
            }
        }
        if keyboards.len() != 1 || mice.len() > 1 {
            return Err(IoError::DeviceAttributionUnavailable(format!(
                "USB {vendor_token}&{product_token} matched {} keyboards and {} mice",
                keyboards.len(),
                mice.len()
            )));
        }
        Self::new(keyboards.into_iter().chain(mice))
    }

    pub fn adapter_handles(&self) -> &HashSet<isize> {
        &self.adapter_handles
    }

    pub fn classify(&self, event: RawInputEvent) -> Attribution {
        if self.adapter_handles.contains(&event.device_handle) {
            return Attribution::AdapterOutput;
        }
        let virtual_key = match event.kind {
            RawInputEventKind::KeyDown { virtual_key, .. } => Some(virtual_key),
            RawInputEventKind::MouseButtonDown => None,
        };
        Attribution::HumanInput(virtual_key)
    }
}

#[cfg(target_os = "windows")]
pub fn enumerate_raw_input_devices() -> Result<Vec<RawInputDeviceInfo>, IoError> {
    win32::enumerate_raw_input_devices()
}

#[cfg(not(target_os = "windows"))]
pub fn enumerate_raw_input_devices() -> Result<Vec<RawInputDeviceInfo>, IoError> {
    Err(IoError::DeviceAttributionUnavailable(
        "Windows Raw Input is unavailable on this platform".into(),
    ))
}

#[cfg(target_os = "windows")]
pub struct RawInputListenerGuard {
    thread_id: std::sync::Arc<std::sync::atomic::AtomicU32>,
    active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

#[cfg(target_os = "windows")]
impl RawInputListenerGuard {
    pub fn start<F>(on_input: F) -> Result<Self, IoError>
    where
        F: Fn(RawInputEvent) + Send + Sync + 'static,
    {
        win32::start_listener(std::sync::Arc::new(on_input))
    }

    pub fn is_active(&self) -> bool {
        self.active.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn stop(&self) {
        use std::sync::atomic::Ordering;
        self.active.store(false, Ordering::Release);
        let thread_id = self.thread_id.load(Ordering::Acquire);
        if thread_id != 0 {
            unsafe { win32::post_quit(thread_id) };
        }
        if let Some(thread) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            if thread.thread().id() != std::thread::current().id() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for RawInputListenerGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread;

    type Handle = isize;
    type Hwnd = isize;
    const RID_INPUT: u32 = 0x10000003;
    const RIDI_DEVICENAME: u32 = 0x20000007;
    const RIDEV_REMOVE: u32 = 0x00000001;
    const RIDEV_INPUTSINK: u32 = 0x00000100;
    const RIDEV_DEVNOTIFY: u32 = 0x00002000;
    const RIM_TYPEMOUSE: u32 = 0;
    const RIM_TYPEKEYBOARD: u32 = 1;
    const RI_KEY_BREAK: u16 = 1;
    const RI_MOUSE_LEFT_BUTTON_DOWN: u16 = 0x0001;
    const RI_MOUSE_RIGHT_BUTTON_DOWN: u16 = 0x0004;
    const RI_MOUSE_MIDDLE_BUTTON_DOWN: u16 = 0x0010;
    const WM_NCCREATE: u32 = 0x0081;
    const WM_INPUT_DEVICE_CHANGE: u32 = 0x00FE;
    const WM_INPUT: u32 = 0x00FF;
    const WM_QUIT: u32 = 0x0012;
    const GWLP_USERDATA: i32 = -21;
    const HWND_MESSAGE: Hwnd = -3;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RawInputDevice {
        usage_page: u16,
        usage: u16,
        flags: u32,
        target: Hwnd,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RawInputDeviceList {
        device: Handle,
        device_type: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(super) struct RawInputHeader {
        device_type: u32,
        size: u32,
        device: Handle,
        w_param: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(super) struct RawKeyboard {
        make_code: u16,
        flags: u16,
        reserved: u16,
        virtual_key: u16,
        message: u32,
        extra_information: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(super) struct RawMouse {
        flags: u16,
        _padding: u16,
        pub(super) button_flags: u16,
        button_data: u16,
        raw_buttons: u32,
        last_x: i32,
        last_y: i32,
        extra_information: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union RawInputData {
        mouse: RawMouse,
        keyboard: RawKeyboard,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RawInput {
        header: RawInputHeader,
        data: RawInputData,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Message {
        hwnd: Hwnd,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        point: Point,
    }

    #[repr(C)]
    struct CreateStructW {
        create_params: *mut c_void,
        instance: Handle,
        menu: Handle,
        parent: Hwnd,
        cy: i32,
        cx: i32,
        y: i32,
        x: i32,
        style: i32,
        name: *const u16,
        class: *const u16,
        extended_style: u32,
    }

    #[repr(C)]
    struct WindowClassExW {
        size: u32,
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        class_extra: i32,
        window_extra: i32,
        instance: Handle,
        icon: Handle,
        cursor: Handle,
        background: Handle,
        menu_name: *const u16,
        class_name: *const u16,
        small_icon: Handle,
    }

    struct ListenerContext {
        callback: Arc<dyn Fn(RawInputEvent) + Send + Sync>,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetRawInputDeviceList(list: *mut RawInputDeviceList, count: *mut u32, size: u32) -> u32;
        fn GetRawInputDeviceInfoW(
            device: Handle,
            command: u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> u32;
        fn GetRawInputData(
            input: Handle,
            command: u32,
            data: *mut c_void,
            size: *mut u32,
            header_size: u32,
        ) -> u32;
        fn RegisterRawInputDevices(devices: *const RawInputDevice, count: u32, size: u32) -> i32;
        fn RegisterClassExW(class: *const WindowClassExW) -> u16;
        fn CreateWindowExW(
            extended_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: Handle,
            instance: Handle,
            parameter: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, message: u32, w_param: usize, l_param: isize) -> isize;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
        fn GetMessageW(message: *mut Message, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn GetCurrentThreadId() -> u32;
        fn PostThreadMessageW(thread_id: u32, message: u32, w_param: usize, l_param: isize) -> i32;
    }

    pub fn enumerate_raw_input_devices() -> Result<Vec<RawInputDeviceInfo>, IoError> {
        let mut count = 0u32;
        let item_size = std::mem::size_of::<RawInputDeviceList>() as u32;
        let first = unsafe { GetRawInputDeviceList(std::ptr::null_mut(), &mut count, item_size) };
        if first == u32::MAX || count == 0 {
            return Err(IoError::DeviceAttributionUnavailable(
                "Raw Input device list is empty".into(),
            ));
        }
        let mut devices = vec![RawInputDeviceList::default(); count as usize];
        let read = unsafe { GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, item_size) };
        if read == u32::MAX {
            return Err(IoError::DeviceAttributionUnavailable(
                "GetRawInputDeviceList failed".into(),
            ));
        }
        devices.truncate(read as usize);
        let mut result = Vec::with_capacity(devices.len());
        for device in devices {
            let mut chars = 0u32;
            let query = unsafe {
                GetRawInputDeviceInfoW(
                    device.device,
                    RIDI_DEVICENAME,
                    std::ptr::null_mut(),
                    &mut chars,
                )
            };
            if query == u32::MAX || chars == 0 || chars > 32768 {
                continue;
            }
            let mut name = vec![0u16; chars as usize + 1];
            let copied = unsafe {
                GetRawInputDeviceInfoW(
                    device.device,
                    RIDI_DEVICENAME,
                    name.as_mut_ptr().cast(),
                    &mut chars,
                )
            };
            if copied == u32::MAX {
                continue;
            }
            let device_name = String::from_utf16_lossy(&name[..(copied as usize).min(name.len())])
                .trim_end_matches('\0')
                .to_string();
            let kind = match device.device_type {
                RIM_TYPEKEYBOARD => RawInputDeviceKind::Keyboard,
                RIM_TYPEMOUSE => RawInputDeviceKind::Mouse,
                _ => RawInputDeviceKind::Other,
            };
            result.push(RawInputDeviceInfo {
                handle: device.device,
                device_name,
                kind,
            });
        }
        Ok(result)
    }

    pub fn start_listener(
        callback: Arc<dyn Fn(RawInputEvent) + Send + Sync>,
    ) -> Result<RawInputListenerGuard, IoError> {
        let thread_id = Arc::new(AtomicU32::new(0));
        let active = Arc::new(AtomicBool::new(false));
        let thread_id_copy = Arc::clone(&thread_id);
        let active_copy = Arc::clone(&active);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("adaptive-raw-input".into())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                thread_id_copy.store(tid, Ordering::Release);
                let class_name: Vec<u16> =
                    "AdaptiveRunnerRawInputWindow\0".encode_utf16().collect();
                let instance = GetModuleHandleW(std::ptr::null());
                let class = WindowClassExW {
                    size: std::mem::size_of::<WindowClassExW>() as u32,
                    style: 0,
                    wnd_proc: Some(raw_input_window_proc),
                    class_extra: 0,
                    window_extra: 0,
                    instance,
                    icon: 0,
                    cursor: 0,
                    background: 0,
                    menu_name: std::ptr::null(),
                    class_name: class_name.as_ptr(),
                    small_icon: 0,
                };
                let _ = RegisterClassExW(&class);
                let context = Box::new(ListenerContext { callback });
                let context_ptr = Box::into_raw(context);
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    0,
                    instance,
                    context_ptr.cast(),
                );
                if hwnd == 0 {
                    let _ = Box::from_raw(context_ptr);
                    let _ = ready_tx.send(Err("CreateWindowExW failed".to_string()));
                    return;
                }
                let devices = [
                    RawInputDevice {
                        usage_page: 0x01,
                        usage: 0x06,
                        flags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
                        target: hwnd,
                    },
                    RawInputDevice {
                        usage_page: 0x01,
                        usage: 0x02,
                        flags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
                        target: hwnd,
                    },
                ];
                if RegisterRawInputDevices(
                    devices.as_ptr(),
                    devices.len() as u32,
                    std::mem::size_of::<RawInputDevice>() as u32,
                ) == 0
                {
                    let _ = DestroyWindow(hwnd);
                    let _ = Box::from_raw(context_ptr);
                    let _ = ready_tx.send(Err("RegisterRawInputDevices failed".to_string()));
                    return;
                }
                active_copy.store(true, Ordering::Release);
                let _ = ready_tx.send(Ok(()));
                let mut message = Message::default();
                while GetMessageW(&mut message, 0, 0, 0) > 0 {}
                active_copy.store(false, Ordering::Release);
                let remove = [
                    RawInputDevice {
                        usage_page: 0x01,
                        usage: 0x06,
                        flags: RIDEV_REMOVE,
                        target: 0,
                    },
                    RawInputDevice {
                        usage_page: 0x01,
                        usage: 0x02,
                        flags: RIDEV_REMOVE,
                        target: 0,
                    },
                ];
                let _ = RegisterRawInputDevices(
                    remove.as_ptr(),
                    remove.len() as u32,
                    std::mem::size_of::<RawInputDevice>() as u32,
                );
                let _ = DestroyWindow(hwnd);
                let _ = Box::from_raw(context_ptr);
            })
            .map_err(|error| IoError::DeviceAttributionUnavailable(error.to_string()))?;
        match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(RawInputListenerGuard {
                thread_id,
                active,
                thread: Mutex::new(Some(thread)),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(IoError::DeviceAttributionUnavailable(error))
            }
            Err(error) => {
                let thread_id = thread_id.load(Ordering::Acquire);
                if thread_id != 0 {
                    unsafe { post_quit(thread_id) };
                }
                let _ = thread.join();
                Err(IoError::DeviceAttributionUnavailable(error.to_string()))
            }
        }
    }

    pub unsafe fn post_quit(thread_id: u32) {
        let _ = PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
    }

    unsafe extern "system" fn raw_input_window_proc(
        hwnd: Hwnd,
        message: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if message == WM_NCCREATE && l_param != 0 {
                let create = &*(l_param as *const CreateStructW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.create_params as isize);
            } else if message == WM_INPUT && l_param != 0 {
                dispatch_raw_input(hwnd, l_param);
            } else if message == WM_INPUT_DEVICE_CHANGE {
                // Handled inside standard GetMessageW loop (RT-08): safe hotplug notification.
            }
        }));
        DefWindowProcW(hwnd, message, w_param, l_param)
    }

    unsafe fn dispatch_raw_input(hwnd: Hwnd, input_handle: isize) {
        let mut size = 0u32;
        let header_size = std::mem::size_of::<RawInputHeader>() as u32;
        if GetRawInputData(
            input_handle,
            RID_INPUT,
            std::ptr::null_mut(),
            &mut size,
            header_size,
        ) == u32::MAX
            || (size as usize) < std::mem::size_of::<RawInput>()
            || size as usize > 4096
        {
            return;
        }
        let word_count =
            (size as usize + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>();
        let mut storage = vec![0usize; word_count];
        if GetRawInputData(
            input_handle,
            RID_INPUT,
            storage.as_mut_ptr().cast(),
            &mut size,
            header_size,
        ) == u32::MAX
        {
            return;
        }
        let raw = &*(storage.as_ptr().cast::<RawInput>());
        let context_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ListenerContext;
        if context_ptr.is_null() {
            return;
        }
        let context = &*context_ptr;
        let event = match raw.header.device_type {
            RIM_TYPEKEYBOARD => {
                let keyboard = raw.data.keyboard;
                if keyboard.flags & RI_KEY_BREAK != 0 {
                    return;
                }
                RawInputEvent {
                    device_handle: raw.header.device,
                    kind: RawInputEventKind::KeyDown {
                        virtual_key: keyboard.virtual_key as u32,
                        scan_code: keyboard.make_code as u32,
                        flags: keyboard.flags as u32,
                    },
                }
            }
            RIM_TYPEMOUSE => {
                let mouse = raw.data.mouse;
                if mouse.button_flags
                    & (RI_MOUSE_LEFT_BUTTON_DOWN
                        | RI_MOUSE_RIGHT_BUTTON_DOWN
                        | RI_MOUSE_MIDDLE_BUTTON_DOWN)
                    == 0
                {
                    return;
                }
                RawInputEvent {
                    device_handle: raw.header.device,
                    kind: RawInputEventKind::MouseButtonDown,
                }
            }
            _ => return,
        };
        (context.callback)(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyboard(handle: isize, path: &str) -> RawInputDeviceInfo {
        RawInputDeviceInfo {
            handle,
            device_name: path.into(),
            kind: RawInputDeviceKind::Keyboard,
        }
    }

    #[test]
    fn adapter_device_events_are_ignored_and_other_devices_are_human() {
        let guard = RawInputGuard::new([10, 11]).unwrap();
        assert_eq!(
            guard.classify(RawInputEvent {
                device_handle: 10,
                kind: RawInputEventKind::KeyDown {
                    virtual_key: 0x41,
                    scan_code: 0x1E,
                    flags: 0
                },
            }),
            Attribution::AdapterOutput
        );
        assert_eq!(
            guard.classify(RawInputEvent {
                device_handle: 22,
                kind: RawInputEventKind::KeyDown {
                    virtual_key: 0x41,
                    scan_code: 0x1E,
                    flags: 0
                },
            }),
            Attribution::HumanInput(Some(0x41))
        );
        assert_eq!(
            guard.classify(RawInputEvent {
                device_handle: 22,
                kind: RawInputEventKind::MouseButtonDown
            }),
            Attribution::HumanInput(None)
        );
    }

    #[test]
    fn usb_identity_requires_one_unambiguous_keyboard_device() {
        let devices = [
            keyboard(10, "\\\\?\\HID#VID_1209&PID_0001&MI_01#KBD"),
            RawInputDeviceInfo {
                handle: 11,
                device_name: "\\\\?\\HID#VID_1209&PID_0001&MI_01#MOUSE".into(),
                kind: RawInputDeviceKind::Mouse,
            },
            keyboard(20, "\\\\?\\HID#VID_046D&PID_C31C#KBD"),
        ];
        let guard = RawInputGuard::for_usb_identity(&devices, 0x1209, 0x0001).unwrap();
        assert_eq!(guard.adapter_handles(), &HashSet::from([10, 11]));
        assert!(RawInputGuard::for_usb_identity(&devices, 0xFFFF, 0xFFFF).is_err());
        let ambiguous = [
            devices[0].clone(),
            keyboard(12, "\\\\?\\HID#VID_1209&PID_0001&MI_01#KBD2"),
        ];
        assert!(RawInputGuard::for_usb_identity(&ambiguous, 0x1209, 0x0001).is_err());
    }

    #[test]
    fn empty_or_zero_handle_sets_fail_closed() {
        assert!(RawInputGuard::new([]).is_err());
        assert!(RawInputGuard::new([0]).is_err());
    }

    #[cfg(all(target_os = "windows", target_pointer_width = "64"))]
    #[test]
    fn win32_raw_input_abi_layout_matches_windows_x64() {
        assert_eq!(std::mem::size_of::<win32::RawMouse>(), 24);
        assert_eq!(std::mem::offset_of!(win32::RawMouse, button_flags), 4);
        assert_eq!(std::mem::size_of::<win32::RawKeyboard>(), 16);
        assert_eq!(std::mem::size_of::<win32::RawInputHeader>(), 24);
    }
}
