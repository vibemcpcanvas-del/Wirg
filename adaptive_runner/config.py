"""Behavioral constants shared by the runner modules."""

import json
import math
import operator
import re
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from numbers import Real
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
    "LSHIFT": 0xA0,
    "RSHIFT": 0xA1,
    "LCTRL": 0xA2,
    "RCTRL": 0xA3,
    "LALT": 0xA4,
    "RALT": 0xA5,
    "LWIN": 0x5B,
    "RWIN": 0x5C,
    "MENU": 0x5D,
    "PRINT_SCREEN": 0x2C,
    "SCROLL_LOCK": 0x91,
    "NUM_LOCK": 0x90,
    "NUMPAD_ENTER": 0x0D,
    "NUMPAD_MUL": 0x6A,
    "NUMPAD_ADD": 0x6B,
    "NUMPAD_SUB": 0x6D,
    "NUMPAD_DEC": 0x6E,
    "NUMPAD_DIV": 0x6F,
    **{f"NUMPAD{digit}": 0x60 + digit for digit in range(10)},
    "GRAVE": 0xC0,
    "MINUS": 0xBD,
    "EQUAL": 0xBB,
    "LBRACKET": 0xDB,
    "RBRACKET": 0xDD,
    "BACKSLASH": 0xDC,
    "SEMICOLON": 0xBA,
    "APOSTROPHE": 0xDE,
    "COMMA": 0xBC,
    "PERIOD": 0xBE,
    "SLASH": 0xBF,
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
    "LSHIFT": "shift_l",
    "RSHIFT": "shift_r",
    "LCTRL": "ctrl_l",
    "RCTRL": "ctrl_r",
    "LALT": "alt_l",
    "RALT": "alt_r",
    "LWIN": "cmd",
    "RWIN": "cmd_r",
    "MENU": "menu",
    "PRINT_SCREEN": "print_screen",
    "SCROLL_LOCK": "scroll_lock",
    "NUM_LOCK": "num_lock",
    "NUMPAD_ENTER": "enter",
    "NUMPAD_MUL": "multiply",
    "NUMPAD_ADD": "add",
    "NUMPAD_SUB": "subtract",
    "NUMPAD_DEC": "decimal",
    "NUMPAD_DIV": "divide",
    **{f"NUMPAD{digit}": f"{digit}" for digit in range(10)},
    "GRAVE": "`",
    "MINUS": "-",
    "EQUAL": "=",
    "LBRACKET": "[",
    "RBRACKET": "]",
    "BACKSLASH": "\\",
    "SEMICOLON": ";",
    "APOSTROPHE": "'",
    "COMMA": ",",
    "PERIOD": ".",
    "SLASH": "/",
}
_TRACKED_KEY_NAMES = ("W", "A", "S", "D", "Q", "E", "R", "F", "SHIFT", "SPACE", "ENTER")
_ACTION_NAMES = frozenset(ACTIONS) - {"WAIT", "NOISE"}
_CONDITION_OPERATORS = {
    "eq": operator.eq, "ne": operator.ne, "lt": operator.lt,
    "lte": operator.le, "gt": operator.gt, "gte": operator.ge,
}
_MAX_RULE_INTERVAL_SECONDS = 3600.0


def normalize_key_name(value: object) -> str:
    """Return the canonical key identifier or fail closed for unsupported values."""
    if not isinstance(value, str):
        raise TypeError("key values must be strings")
    name = value.strip().upper()
    if not name:
        raise ValueError("key must not be empty")
    if "+" in name and name != "+":
        return normalize_key_chord(name)
    punctuation = {
        "`": "GRAVE", "~": "GRAVE", "-": "MINUS", "_": "MINUS",
        "+": "EQUAL", "=": "EQUAL", "[": "LBRACKET", "{": "LBRACKET",
        "]": "RBRACKET", "}": "RBRACKET", "\\": "BACKSLASH", "|": "BACKSLASH",
        ";": "SEMICOLON", ":": "SEMICOLON", "'": "APOSTROPHE", '"': "APOSTROPHE",
        ",": "COMMA", "<": "COMMA", ".": "PERIOD", ">": "PERIOD",
        "/": "SLASH", "?": "SLASH",
    }
    if name in punctuation:
        return punctuation[name]
    if name in _SPECIAL_KEY_CODES:
        return name
    if re.fullmatch(r"[A-Z]", name):
        return name.lower()
    if re.fullmatch(r"[0-9]", name):
        return name
    if re.fullmatch(r"F(?:[1-9]|1[0-2])", name):
        return name
    raise ValueError(f"unsupported key: {value!r}")


def normalize_key_chord(value: str) -> str:
    parts = [part.strip() for part in value.split("+")]
    if not 2 <= len(parts) <= 4 or any(not part for part in parts):
        raise ValueError(f"unsupported key chord: {value!r}")
    modifiers: set[str] = set()
    modifier_identities: set[str] = set()
    main_key: str | None = None
    for part in parts:
        canonical = normalize_key_name_single(part)
        if canonical in {"SHIFT", "CTRL", "ALT", "LSHIFT", "RSHIFT", "LCTRL", "RCTRL", "LALT", "RALT"}:
            identity = {
                "SHIFT": "LSHIFT", "LSHIFT": "LSHIFT", "RSHIFT": "RSHIFT",
                "CTRL": "LCTRL", "LCTRL": "LCTRL", "RCTRL": "RCTRL",
                "ALT": "LALT", "LALT": "LALT", "RALT": "RALT",
            }[canonical]
            if identity in modifier_identities:
                raise ValueError(f"duplicate modifier in key chord: {value!r}")
            modifier_identities.add(identity)
            modifiers.add(canonical)
        elif main_key is None:
            main_key = canonical
        else:
            raise ValueError(f"key chord must contain one non-modifier key: {value!r}")
    if main_key is None:
        raise ValueError(f"key chord must contain one non-modifier key: {value!r}")
    ordered = [
        modifier
        for modifier in ("CTRL", "LCTRL", "RCTRL", "ALT", "LALT", "RALT", "SHIFT", "LSHIFT", "RSHIFT")
        if modifier in modifiers
    ]
    ordered.append(main_key)
    return "+".join(ordered)


def normalize_key_name_single(value: str) -> str:
    name = value.strip().upper()
    if not name:
        raise ValueError("key must not be empty")
    punctuation = {
        "`": "GRAVE", "~": "GRAVE", "-": "MINUS", "_": "MINUS",
        "+": "EQUAL", "=": "EQUAL", "[": "LBRACKET", "{": "LBRACKET",
        "]": "RBRACKET", "}": "RBRACKET", "\\": "BACKSLASH", "|": "BACKSLASH",
        ";": "SEMICOLON", ":": "SEMICOLON", "'": "APOSTROPHE", '"': "APOSTROPHE",
        ",": "COMMA", "<": "COMMA", ".": "PERIOD", ">": "PERIOD",
        "/": "SLASH", "?": "SLASH",
    }
    if name in punctuation:
        return punctuation[name]
    if name in _SPECIAL_KEY_CODES:
        return name
    if re.fullmatch(r"[A-Z]", name):
        return name.lower()
    if re.fullmatch(r"[0-9]", name):
        return name
    if re.fullmatch(r"F(?:[1-9]|1[0-2])", name):
        return name
    raise ValueError(f"unsupported key: {value!r}")


def key_chord_parts(value: object) -> tuple[str, ...]:
    return tuple(normalize_key_name(value).split("+"))


def key_to_vk(value: object) -> int:
    name = normalize_key_name(value)
    if "+" in name:
        raise ValueError("key chord does not have a single virtual-key code")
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


def supported_key_names() -> tuple[str, ...]:
    """Return every key name accepted by the canonical key validator."""
    candidates = (
        *_SPECIAL_KEY_CODES,
        *(chr(code) for code in range(ord("A"), ord("Z") + 1)),
        *(str(value) for value in range(10)),
        *(f"F{value}" for value in range(1, 13)),
    )
    return tuple(dict.fromkeys(normalize_key_name(name) for name in candidates))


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
class InputCondition:
    state_index: int
    operator: str
    value: float

    def __post_init__(self) -> None:
        if isinstance(self.state_index, bool) or not isinstance(self.state_index, int):
            raise TypeError("condition state_index must be an integer")
        if not 0 <= self.state_index < STATE_DIM:
            raise ValueError(f"condition state_index must be from 0 through {STATE_DIM - 1}")
        if not isinstance(self.operator, str) or self.operator not in _CONDITION_OPERATORS:
            raise ValueError("condition operator must be eq, ne, lt, lte, gt, or gte")
        object.__setattr__(self, "value", _finite_number(self.value, "condition value"))

    @classmethod
    def from_mapping(cls, data: Mapping[str, object]) -> "InputCondition":
        if not isinstance(data, Mapping) or set(data) != {"state_index", "operator", "value"}:
            raise ValueError("each condition must define state_index, operator, and value")
        return cls(data["state_index"], data["operator"], data["value"])

    def matches(self, state: Sequence[float]) -> bool:
        return bool(_CONDITION_OPERATORS[self.operator](state[self.state_index], self.value))

    def to_mapping(self) -> dict[str, object]:
        return {"state_index": self.state_index, "operator": self.operator, "value": self.value}


@dataclass(frozen=True)
class InputRule:
    keys: Sequence[str]
    conditions: Sequence[InputCondition] = ()
    minimum_interval_seconds: float = 0.0
    refresh_interval_seconds: float | None = None

    def __post_init__(self) -> None:
        keys = _normalize_key_sequence(self.keys, "input rule keys")
        if not keys or len(set(keys)) != len(keys):
            raise ValueError("input rule keys must be non-empty and unique")
        object.__setattr__(self, "keys", keys)
        conditions = _normalize_conditions(self.conditions)
        object.__setattr__(self, "conditions", conditions)
        minimum = _finite_interval(self.minimum_interval_seconds, "minimum interval")
        refresh = self.refresh_interval_seconds
        if refresh is not None:
            refresh = _finite_interval(refresh, "refresh interval")
            if refresh <= 0 or refresh < minimum:
                raise ValueError("refresh interval must be positive and at least the minimum interval")
        object.__setattr__(self, "minimum_interval_seconds", minimum)
        object.__setattr__(self, "refresh_interval_seconds", refresh)

    @classmethod
    def from_mapping(cls, data: Mapping[str, object]) -> "InputRule":
        allowed = {"keys", "conditions", "minimum_interval_seconds", "refresh_interval_seconds"}
        if not isinstance(data, Mapping) or set(data) - allowed or "keys" not in data:
            raise ValueError("input rule must define keys and only supported fields")
        raw_conditions = data.get("conditions", ())
        if isinstance(raw_conditions, (str, bytes)) or not isinstance(raw_conditions, Sequence):
            raise TypeError("input rule conditions must be an array")
        conditions = tuple(
            item if isinstance(item, InputCondition) else InputCondition.from_mapping(item)
            for item in raw_conditions
        )
        return cls(
            data["keys"], conditions,
            data.get("minimum_interval_seconds", 0.0),
            data.get("refresh_interval_seconds"),
        )

    def applies(self, state: Sequence[float]) -> bool:
        return all(condition.matches(state) for condition in self.conditions)

    def to_mapping(self) -> dict[str, object]:
        result: dict[str, object] = {"keys": list(self.keys)}
        if self.conditions:
            result["conditions"] = [condition.to_mapping() for condition in self.conditions]
        if self.minimum_interval_seconds:
            result["minimum_interval_seconds"] = self.minimum_interval_seconds
        if self.refresh_interval_seconds is not None:
            result["refresh_interval_seconds"] = self.refresh_interval_seconds
        return result


@dataclass(frozen=True)
class KeymapConfig:
    """Immutable normalized keyboard bindings for actions and observations."""

    action_keys: Mapping[str, str]
    noise_keys: Sequence[str] = NOISE_KEYS
    arm_toggle_key: str = "CAPS_LOCK"
    shutdown_key: str = "PAUSE"
    tracked_keys: Sequence[str] = _TRACKED_KEY_NAMES
    input_rules: Sequence[InputRule] = ()
    state_vars: Sequence[Mapping[str, object]] = ()
    timer_pools: Sequence[Mapping[str, object]] = ()
    reaction_windows: Sequence[Mapping[str, object]] = ()
    behavior_rules: Sequence[Mapping[str, object]] = ()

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
        reserved_vks = {
            normalize_virtual_key(key_to_vk(part))
            for key in (*normalized_actions.values(), *normalized_noise)
            for part in key_chord_parts(key)
        }
        arm_vk = normalize_virtual_key(key_to_vk(arm_key))
        shutdown_vk = normalize_virtual_key(key_to_vk(shutdown_key))
        if arm_vk == shutdown_vk:
            raise ValueError("arm_toggle_key and shutdown_key must be different")
        if arm_vk in reserved_vks or shutdown_vk in reserved_vks:
            raise ValueError("control hotkeys must not overlap action_keys or noise_keys")
        object.__setattr__(self, "arm_toggle_key", arm_key)
        object.__setattr__(self, "shutdown_key", shutdown_key)

        normalized_tracked = _normalize_key_sequence(self.tracked_keys, "tracked_keys")
        if len(normalized_tracked) != KEYBOARD_DIM:
            raise ValueError(f"tracked_keys must contain exactly {KEYBOARD_DIM} keys")
        if any("+" in key for key in normalized_tracked):
            raise ValueError("tracked_keys must contain single keys")
        object.__setattr__(self, "tracked_keys", normalized_tracked)

        rules = _normalize_input_rules(self.input_rules)
        available_keys = set(normalized_actions.values()) | set(normalized_noise)
        reserved_keys = {arm_key, shutdown_key}
        if any(key not in available_keys or key in reserved_keys for rule in rules for key in rule.keys):
            raise ValueError("input rule keys must match an available action key or noise key")
        object.__setattr__(self, "input_rules", rules)
        for ext_field in ("state_vars", "timer_pools", "reaction_windows", "behavior_rules"):
            raw_ext = getattr(self, ext_field)
            if isinstance(raw_ext, (str, bytes)) or not isinstance(raw_ext, Sequence):
                raise TypeError(f"{ext_field} must be an array")
            object.__setattr__(self, ext_field, tuple(dict(item) if isinstance(item, Mapping) else item for item in raw_ext))

    @classmethod
    def from_mapping(cls, data: Mapping[str, object]) -> "KeymapConfig":
        if not isinstance(data, Mapping):
            raise ValueError("keymap JSON root must be an object")
        allowed = {
            "action_keys",
            "noise_keys",
            "arm_toggle_key",
            "shutdown_key",
            "tracked_keys",
            "input_rules",
            "state_vars",
            "timer_pools",
            "reaction_windows",
            "behavior_rules",
        }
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
            input_rules=data.get("input_rules", ()),
            state_vars=data.get("state_vars", ()),
            timer_pools=data.get("timer_pools", ()),
            reaction_windows=data.get("reaction_windows", ()),
            behavior_rules=data.get("behavior_rules", ()),
        )

    @property
    def action_vks(self) -> Mapping[str, int]:
        return MappingProxyType({action: key_to_vk(key_chord_parts(key)[-1]) for action, key in self.action_keys.items()})

    @property
    def noise_vks(self) -> tuple[int, ...]:
        return tuple(key_to_vk(key_chord_parts(key)[-1]) for key in self.noise_keys)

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
        return next(
            (
                key_chord_parts(name)[-1]
                for name in names
                if normalize_virtual_key(key_to_vk(key_chord_parts(name)[-1]))
                == normalize_virtual_key(virtual_key)
            ),
            None,
        )

    def to_mapping(self) -> dict[str, object]:
        result: dict[str, object] = {
            "action_keys": dict(self.action_keys),
            "noise_keys": list(self.noise_keys),
            "arm_toggle_key": self.arm_toggle_key,
            "shutdown_key": self.shutdown_key,
            "tracked_keys": list(self.tracked_keys),
        }
        if self.input_rules:
            result["input_rules"] = [rule.to_mapping() for rule in self.input_rules]
        for ext_field in ("state_vars", "timer_pools", "reaction_windows", "behavior_rules"):
            ext_val = getattr(self, ext_field)
            if ext_val:
                result[ext_field] = [dict(item) if isinstance(item, Mapping) else item for item in ext_val]
        return result


def _normalize_key_sequence(value: object, field_name: str) -> tuple[str, ...]:
    if isinstance(value, (str, bytes)) or not isinstance(value, Sequence):
        raise TypeError(f"{field_name} must be an array of key strings")
    return tuple(normalize_key_name(key) for key in value)


def _finite_number(value: object, field_name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, Real):
        raise TypeError(f"{field_name} must be a number")
    try:
        number = float(value)
    except (OverflowError, TypeError, ValueError) as exc:
        raise ValueError(f"{field_name} must be finite") from exc
    if not math.isfinite(number):
        raise ValueError(f"{field_name} must be finite")
    return number


def _finite_interval(value: object, field_name: str) -> float:
    number = _finite_number(value, field_name)
    if not 0.0 <= number <= _MAX_RULE_INTERVAL_SECONDS:
        raise ValueError(f"{field_name} must be finite and from 0 through {_MAX_RULE_INTERVAL_SECONDS:g}")
    return number


def _normalize_conditions(value: object) -> tuple[InputCondition, ...]:
    if isinstance(value, (str, bytes)) or not isinstance(value, Sequence):
        raise TypeError("input rule conditions must be an array")
    if any(not isinstance(condition, InputCondition) for condition in value):
        raise TypeError("input rule conditions must contain InputCondition values")
    return tuple(value)


def _normalize_input_rules(value: object) -> tuple[InputRule, ...]:
    if isinstance(value, (str, bytes)) or not isinstance(value, Sequence):
        raise TypeError("input_rules must be an array")
    rules = tuple(
        item if isinstance(item, InputRule) else InputRule.from_mapping(item)
        for item in value
    )
    if any(not isinstance(rule, InputRule) for rule in rules):
        raise TypeError("input_rules must contain rule objects")
    return rules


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
