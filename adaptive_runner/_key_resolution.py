"""Normalize Layer 1 and Tk key representations for keymap lookup."""

from adaptive_runner.config import KeymapConfig, key_to_vk, normalize_key_name, normalize_virtual_key

_ALIASES = {
    "return": "ENTER", "escape": "ESC", "control": "CTRL",
    "control_l": "CTRL", "control_r": "CTRL", "shift_l": "SHIFT",
    "shift_r": "SHIFT", "alt_l": "ALT", "alt_r": "ALT",
    "backspace": "BACKSPACE", "prior": "PAGE_UP", "next": "PAGE_DOWN",
}
_VK_NAMES = (
    "SPACE ENTER ESC TAB SHIFT CTRL ALT BACKSPACE DELETE HOME END PAGE_UP PAGE_DOWN"
    " INSERT UP DOWN LEFT RIGHT CAPS_LOCK PAUSE"
).split() + list("abcdefghijklmnopqrstuvwxyz0123456789") + [f"F{i}" for i in range(1, 13)]
_NAME_BY_VK = {normalize_virtual_key(key_to_vk(name)): normalize_key_name(name) for name in _VK_NAMES}


def canonicalize_key(raw_key: object, vk: object = None) -> tuple[str | None, str | None, int | None]:
    """Return display key, KeymapConfig name, and normalized virtual key."""
    symbol = raw_key if isinstance(raw_key, str) else None
    if symbol is None:
        symbol = getattr(raw_key, "keysym", None) or getattr(raw_key, "name", None)
        if not isinstance(symbol, str):
            symbol = getattr(raw_key, "char", None)
    if isinstance(symbol, str) and symbol.strip():
        text = symbol.strip()
        canonical = _ALIASES.get(text.casefold())
        if canonical is None:
            try:
                canonical = normalize_key_name(text)
            except (TypeError, ValueError):
                canonical = None
        if canonical is not None:
            return text, canonical, normalize_virtual_key(key_to_vk(canonical))
    if isinstance(vk, int) and not isinstance(vk, bool):
        normalized_vk = normalize_virtual_key(vk)
        return symbol, _NAME_BY_VK.get(normalized_vk), normalized_vk
    return symbol, None, None


def normalize_binding_key(raw_key: object) -> str:
    """Return a supported keymap name from a customized key value."""
    _, canonical, _ = canonicalize_key(raw_key, getattr(raw_key, "vk", None))
    if canonical is None:
        raise ValueError(f"unsupported key: {raw_key!r}")
    return canonical


def validate_editable_keymap(keymap: KeymapConfig) -> None:
    action_codes = tuple(key_to_vk(key) for key in keymap.action_keys.values())
    noise_codes = tuple(key_to_vk(key) for key in keymap.noise_keys)
    tracked_codes = tuple(key_to_vk(key) for key in keymap.tracked_keys)
    if len(set(action_codes)) != len(action_codes):
        raise ValueError("action keys must be unique")
    if len(set(noise_codes)) != len(noise_codes):
        raise ValueError("noise keys must be unique")
    if len(set(tracked_codes)) != len(tracked_codes):
        raise ValueError("tracked keys must be unique")
