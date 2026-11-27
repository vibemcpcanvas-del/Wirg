"""Behavioral constants shared by the runner modules."""

import json
import re
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from types import MappingProxyType

STATE_DIM = 14
TIME_STEPS = 20
KEYBOARD_DIM = 11
MOUSE_DIM = 4
OS_META_DIM = 2
TIME_SERIES_DIM = KEYBOARD_DIM + MOUSE_DIM + OS_META_DIM
OBSERVATION_RATE_HZ = 10.0
ACTION_INTERVAL_SECONDS = 0.35
ACTION_SETTLE_SECONDS = 0.02
TAKEOVER_DEBOUNCE_SECONDS = 4.0
HANDOFF_COOLDOWN_SECONDS = 0.5
LEARNING_RATE = 0.0001
DISCOUNT_FACTOR = 0.95
INITIAL_EPSILON = 0.99
MINIMUM_EPSILON = 0.05
EPSILON_DECAY = 0.99995
TARGET_SYNC_INTERVAL = 500
GRADIENT_CLIP_NORM = 1.0
REWARD_MINIMUM = -10.0
REWARD_MAXIMUM = 10.0

ACTIONS = (
    "NOISE",
    "WAIT",
    "TELEPORT",
    "BATTERY",
    "SNACK",
    "REST",
    "SHOWBOAT",
    "TURN_BACK",
    "TURN_LEFT",
    "TURN_RIGHT",
)
NOISE_KEYS = ("4", "2", "e", "w", "a", "t", "PAGE_DOWN", "f", "g")
ACTION_KEYS = {
    "TELEPORT": "UP",
    "BATTERY": "d",
    "SNACK": "x",
    "REST": "w",
    "SHOWBOAT": "q",
    "TURN_BACK": "s",
    "TURN_LEFT": "LEFT",
    "TURN_RIGHT": "RIGHT",
}
TRACKED_VK_CODES = (0x57, 0x41, 0x53, 0x44, 0x51, 0x45, 0x52, 0x46, 0x10, 0x20, 0x0D)
CHECKPOINT_PATH = Path("adaptive_runner_dqn_v4_1_online.pth")

_SPECIAL_KEY_CODES = {
    "SPACE": 0x20,
    "ENTER": 0x0D,
    "ESC": 0x1B,
    "TAB": 0x09,
    "SHIFT": 0x10,
    "CTRL": 0x11,
    "ALT": 0x12,
    "BACKSPACE": 0x08,
    "DELETE": 0x2E,
    "HOME": 0x24,
    "END": 0x23,
    "PAGE_UP": 0x21,
    "PAGE_DOWN": 0x22,
    "INSERT": 0x2D,
    "UP": 0x26,
    "DOWN": 0x28,
    "LEFT": 0x25,
    "RIGHT": 0x27,
    "CAPS_LOCK": 0x14,
    "PAUSE": 0x13,
}
_SPECIAL_PYNPUT_NAMES = {
    "SPACE": "space",
    "ENTER": "enter",
    "ESC": "esc",
    "TAB": "tab",
    "SHIFT": "shift",
    "CTRL": "ctrl",
    "ALT": "alt",
    "BACKSPACE": "backspace",
    "DELETE": "delete",
    "HOME": "home",
    "END": "end",
    "PAGE_UP": "page_up",
    "PAGE_DOWN": "page_down",
    "INSERT": "insert",
    "UP": "up",
    "DOWN": "down",
    "LEFT": "left",
    "RIGHT": "right",
    "CAPS_LOCK": "caps_lock",
    "PAUSE": "pause",
}
_TRACKED_KEY_NAMES = ("W", "A", "S", "D", "Q", "E", "R", "F", "SHIFT", "SPACE", "ENTER")
_ACTION_NAMES = frozenset(ACTIONS) - {"WAIT", "NOISE"}


def normalize_key_name(value: object) -> str:
    """Return the canonical key identifier or fail closed for unsupported values."""
    if not isinstance(value, str):
        raise TypeError("key values must be strings")
    name = value.strip().upper()
    if not name:
        raise ValueError("key must not be empty")
    if name in _SPECIAL_KEY_CODES:
        return name
    if re.fullmatch(r"[A-Z]", name):
        return name.lower()
    if re.fullmatch(r"[0-9]", name):
        return name
    if re.fullmatch(r"F(?:[1-9]|1[0-2])", name):
        return name
    raise ValueError(f"unsupported key: {value!r}")


def key_to_vk(value: object) -> int:
    name = normalize_key_name(value)
    if name in _SPECIAL_KEY_CODES:
        return _SPECIAL_KEY_CODES[name]
    if len(name) == 1 and name.isalpha():
        return ord(name.upper())
    if len(name) == 1 and name.isdigit():
        return ord(name)
    if name.startswith("F"):
        return 0x6F + int(name[1:])
    raise ValueError(f"unsupported key: {value!r}")


def key_to_pynput_name(value: object) -> str:
    name = normalize_key_name(value)
    return _SPECIAL_PYNPUT_NAMES.get(name, name.lower())


def normalize_virtual_key(virtual_key: int) -> int:
    """Fold left/right modifier codes into the supported generic key codes."""
    return {
        0xA0: 0x10,
        0xA1: 0x10,
        0xA2: 0x11,
        0xA3: 0x11,
        0xA4: 0x12,
        0xA5: 0x12,
    }.get(virtual_key, virtual_key)


@dataclass(frozen=True)
class KeymapConfig:
    """Immutable normalized keyboard bindings for actions and observations."""

    action_keys: Mapping[str, str]
    noise_keys: Sequence[str] = NOISE_KEYS
    arm_toggle_key: str = "CAPS_LOCK"
    shutdown_key: str = "PAUSE"
    tracked_keys: Sequence[str] = _TRACKED_KEY_NAMES

    def __post_init__(self) -> None:
        if not isinstance(self.action_keys, Mapping):
            raise TypeError("action_keys must be an object mapping actions to keys")
        action_names = set(self.action_keys)
        if action_names != _ACTION_NAMES:
            raise ValueError("action_keys must contain exactly the supported non-WAIT, non-NOISE actions")
        normalized_actions = {
            action: normalize_key_name(key)
            for action, key in self.action_keys.items()
        }
        object.__setattr__(self, "action_keys", MappingProxyType(normalized_actions))

        normalized_noise = _normalize_key_sequence(self.noise_keys, "noise_keys")
        if not normalized_noise:
            raise ValueError("noise_keys must contain at least one key")
        object.__setattr__(self, "noise_keys", normalized_noise)

        arm_key = normalize_key_name(self.arm_toggle_key)
        shutdown_key = normalize_key_name(self.shutdown_key)
        if key_to_vk(arm_key) == key_to_vk(shutdown_key):
            raise ValueError("arm_toggle_key and shutdown_key must be different")
        reserved_vks = {key_to_vk(key) for key in normalized_actions.values()}
        reserved_vks.update(key_to_vk(key) for key in normalized_noise)
        if key_to_vk(arm_key) in reserved_vks or key_to_vk(shutdown_key) in reserved_vks:
            raise ValueError("control hotkeys must not overlap action_keys or noise_keys")
        object.__setattr__(self, "arm_toggle_key", arm_key)
        object.__setattr__(self, "shutdown_key", shutdown_key)

        normalized_tracked = _normalize_key_sequence(self.tracked_keys, "tracked_keys")
        if len(normalized_tracked) != KEYBOARD_DIM:
            raise ValueError(f"tracked_keys must contain exactly {KEYBOARD_DIM} keys")
        object.__setattr__(self, "tracked_keys", normalized_tracked)

    @classmethod
    def from_mapping(cls, data: Mapping[str, object]) -> "KeymapConfig":
        if not isinstance(data, Mapping):
            raise ValueError("keymap JSON root must be an object")
        allowed = {"action_keys", "noise_keys", "arm_toggle_key", "shutdown_key", "tracked_keys"}
        unknown = set(data) - allowed
        if unknown:
            raise ValueError(f"unknown keymap fields: {', '.join(sorted(map(str, unknown)))}")
        if "action_keys" not in data:
            raise ValueError("keymap must define action_keys")
        return cls(
            action_keys=data["action_keys"],
            noise_keys=data.get("noise_keys", NOISE_KEYS),
            arm_toggle_key=data.get("arm_toggle_key", "CAPS_LOCK"),
            shutdown_key=data.get("shutdown_key", "PAUSE"),
            tracked_keys=data.get("tracked_keys", _TRACKED_KEY_NAMES),
        )

    @property
    def action_vks(self) -> Mapping[str, int]:
        return MappingProxyType({action: key_to_vk(key) for action, key in self.action_keys.items()})

    @property
    def noise_vks(self) -> tuple[int, ...]:
        return tuple(key_to_vk(key) for key in self.noise_keys)

    @property
    def tracked_vks(self) -> tuple[int, ...]:
        return tuple(key_to_vk(key) for key in self.tracked_keys)

    @property
    def arm_toggle_vk(self) -> int:
        return key_to_vk(self.arm_toggle_key)

    @property
    def shutdown_vk(self) -> int:
        return key_to_vk(self.shutdown_key)

    def name_for_vk(self, virtual_key: int) -> str | None:
        names = (
            self.arm_toggle_key,
            self.shutdown_key,
            *self.action_keys.values(),
            *self.noise_keys,
            *self.tracked_keys,
        )
        return next((name for name in names if key_to_vk(name) == virtual_key), None)

    def to_mapping(self) -> dict[str, object]:
        return {
            "action_keys": dict(self.action_keys),
            "noise_keys": list(self.noise_keys),
            "arm_toggle_key": self.arm_toggle_key,
            "shutdown_key": self.shutdown_key,
            "tracked_keys": list(self.tracked_keys),
        }


def _normalize_key_sequence(value: object, field_name: str) -> tuple[str, ...]:
    if isinstance(value, (str, bytes)) or not isinstance(value, Sequence):
        raise TypeError(f"{field_name} must be an array of key strings")
    return tuple(normalize_key_name(key) for key in value)


def default_keymap() -> KeymapConfig:
    return KeymapConfig(
        action_keys=ACTION_KEYS,
        noise_keys=NOISE_KEYS,
        tracked_keys=_TRACKED_KEY_NAMES,
    )


def load_keymap(path: str | Path) -> KeymapConfig:
    try:
        encoded = Path(path).read_bytes()
        if encoded.startswith((b"\xff\xfe", b"\xfe\xff")):
            text = encoded.decode("utf-16")
        else:
            text = encoded.decode("utf-8-sig")
    except UnicodeDecodeError as exc:
        raise ValueError("invalid keymap encoding") from exc

    try:
        data = json.loads(text)
    except json.JSONDecodeError as exc:
        raise ValueError(f"invalid keymap JSON: {exc.msg}") from exc
    if not isinstance(data, dict):
        raise ValueError("keymap JSON root must be an object")
    return KeymapConfig.from_mapping(data)

