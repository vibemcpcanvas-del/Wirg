"""Transactional keymap editing shared by GUI and command-line clients."""

from __future__ import annotations

import json
import os
import tempfile
from collections.abc import Sequence
from pathlib import Path

from io_simulator import Simulator

from ._key_resolution import canonicalize_key, normalize_binding_key, validate_editable_keymap
from ._input_rule_conflicts import conditions_overlap
from .config import InputRule, KeymapConfig, default_keymap, key_to_vk, load_keymap
from .simulator_bridge import AdaptiveRunnerBridge


class KeymapCustomizerSession:
    def __init__(self, keymap=None, source_path=None):
        self._source_path = None if source_path is None else Path(source_path)
        if keymap is None:
            keymap = load_keymap(self._source_path) if self._source_path is not None else default_keymap()
        if not isinstance(keymap, KeymapConfig):
            raise TypeError("keymap must be a KeymapConfig")
        validate_editable_keymap(keymap)
        self._keymap = self._saved_keymap = keymap

    @property
    def keymap(self):
        return self._keymap

    @property
    def saved_keymap(self):
        return self._saved_keymap

    @property
    def source_path(self):
        return self._source_path

    def set_action_key(self, action_name, raw_key):
        action = self._action_name(action_name)
        key = normalize_binding_key(raw_key)
        if key == self._keymap.action_keys[action]:
            return self._keymap
        code = key_to_vk(key)
        if any(key_to_vk(value) == code for name, value in self._keymap.action_keys.items() if name != action):
            raise ValueError("action keys must be unique")
        if code in self._keymap.noise_vks or code in (self._keymap.arm_toggle_vk, self._keymap.shutdown_vk):
            raise ValueError("action key conflicts with another binding")
        return self._replace(action_keys={**self._keymap.action_keys, action: key})

    def set_control_hotkey(self, role, raw_key):
        if role not in ("arm_toggle", "shutdown"):
            raise ValueError("role must be arm_toggle or shutdown")
        field = f"{role}_key"
        return self._replace(**{field: normalize_binding_key(raw_key)})

    def set_noise_keys(self, keys):
        if isinstance(keys, (str, bytes)) or not isinstance(keys, Sequence):
            raise TypeError("noise keys must be a sequence")
        normalized = tuple(normalize_binding_key(key) for key in keys)
        codes = tuple(key_to_vk(key) for key in normalized)
        if len(set(codes)) != len(codes):
            raise ValueError("noise keys must be unique")
        old_conflicts = set(self._keymap.noise_vks) & set(self._keymap.action_vks.values())
        new_conflicts = set(codes) & set(self._keymap.action_vks.values())
        if not new_conflicts <= old_conflicts:
            raise ValueError("noise keys conflict with action bindings")
        return self._replace(noise_keys=normalized)

    def set_tracked_key(self, index, raw_key):
        if isinstance(index, bool) or not isinstance(index, int):
            raise TypeError("tracked key index must be an integer")
        tracked = list(self._keymap.tracked_keys)
        if not 0 <= index < len(tracked):
            raise IndexError("tracked key index is out of range")
        key = normalize_binding_key(raw_key)
        if any(key_to_vk(value) == key_to_vk(key) for position, value in enumerate(tracked) if position != index):
            raise ValueError("tracked keys must be unique")
        tracked[index] = key
        return self._replace(tracked_keys=tracked)

    def add_input_rule(self, value):
        rule = self.validate_input_rule(value)
        self._replace(input_rules=(*self._keymap.input_rules, rule))
        return rule

    def set_input_rules(self, rules):
        candidate = self._replace(input_rules=tuple(rules))
        self._keymap = candidate
        return candidate

    def validate_input_rule(self, value):
        rule = value if isinstance(value, InputRule) else InputRule.from_mapping(value)
        for existing in self._keymap.input_rules:
            if set(existing.keys).isdisjoint(rule.keys) and conditions_overlap(existing, rule):
                raise ValueError("input rules conflict because their active key sets do not overlap")
        if rule in self._keymap.input_rules:
            raise ValueError("input rule already exists")
        values = self._keymap.to_mapping()
        values["input_rules"] = [*self._keymap.input_rules, rule]
        candidate = KeymapConfig.from_mapping(values)
        validate_editable_keymap(candidate)
        return rule

    def remove_input_rule(self, index):
        if isinstance(index, bool) or not isinstance(index, int):
            raise TypeError("input rule index must be an integer")
        rules = list(self._keymap.input_rules)
        if not 0 <= index < len(rules):
            raise IndexError("input rule index is out of range")
        rules.pop(index)
        return self._replace(input_rules=rules)

    def reset_default(self):
        self._keymap = default_keymap()
        return self._keymap

    def load(self, path):
        loaded = load_keymap(path)
        validate_editable_keymap(loaded)
        self._keymap = self._saved_keymap = loaded
        self._source_path = Path(path)
        return loaded

    def save(self, path):
        destination = Path(path)
        encoded = json.dumps(self._keymap.to_mapping(), ensure_ascii=False, indent=2) + "\n"
        descriptor, temporary = tempfile.mkstemp(prefix=f".{destination.name}.", suffix=".tmp", dir=destination.parent)
        try:
            with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as stream:
                stream.write(encoded)
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(temporary, destination)
        except BaseException:
            try:
                os.unlink(temporary)
            except FileNotFoundError:
                pass
            raise
        self._saved_keymap = self._keymap
        self._source_path = destination
        return destination

    def test_key_binding(self, raw_key):
        display_key, canonical, vk = canonicalize_key(raw_key, getattr(raw_key, "vk", None))
        if canonical is None:
            raise ValueError(f"unsupported key: {raw_key!r}")
        simulator = Simulator()
        event = simulator.process_event("key_tap", key=display_key, vk=vk)
        return AdaptiveRunnerBridge(keymap=self._keymap).consume_event(event)

    def _replace(self, **updates):
        values = self._keymap.to_mapping()
        values.update(updates)
        candidate = KeymapConfig.from_mapping(values)
        validate_editable_keymap(candidate)
        self._keymap = candidate
        return candidate

    def _action_name(self, name):
        if not isinstance(name, str):
            raise TypeError("action name must be a string")
        action = name.strip().upper()
        if action not in self._keymap.action_keys:
            raise ValueError(f"unsupported action: {name!r}")
        return action
