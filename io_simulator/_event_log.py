from __future__ import annotations

import json
import threading
from pathlib import Path


class EventLog:
    def __init__(self, path):
        self._stream = Path(path).open("w", encoding="utf-8", newline="")
        self._lock = threading.Lock()

    def __call__(self, record):
        with self._lock:
            self._stream.write(json.dumps(record, separators=(",", ":")) + chr(10))
            self._stream.flush()

    def close(self):
        with self._lock:
            self._stream.close()

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc_value, traceback):
        self.close()
