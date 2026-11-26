"""Thread-safe presentation scheduling with a UI-thread-owned Tk runtime."""

from __future__ import annotations

import queue
import threading
import time
from dataclasses import dataclass
from typing import Callable, Protocol


@dataclass(frozen=True)
class PresentationEvent:
    kind: str
    payload: object = None


@dataclass(frozen=True)
class RunnerStatus:
    active: bool
    score: float
    epsilon: float
    reason: str


class PresentationScheduler(Protocol):
    def post(self, event: PresentationEvent) -> None: ...


class ThreadSafePresentationQueue:
    """Worker-safe event ingress whose drain is restricted to its owner thread."""

    def __init__(self, owner_thread: int | None = None) -> None:
        self._owner_thread = threading.get_ident() if owner_thread is None else owner_thread
        self._events: queue.SimpleQueue[PresentationEvent] = queue.SimpleQueue()

    def post(self, event: PresentationEvent) -> None:
        self._events.put(event)

    def drain(self, handle: Callable[[PresentationEvent], object]) -> int:
        if threading.get_ident() != self._owner_thread:
            raise RuntimeError("presentation events must be drained on the UI thread")
        handled = 0
        while True:
            try:
                event = self._events.get_nowait()
            except queue.Empty:
                return handled
            handle(event)
            handled += 1


class TkPresentation:
    """Small Tk overlay. Every Tk method is called by the creating thread."""

    def __init__(self, poll_interval_ms: int = 50) -> None:
        import tkinter as tk

        self._tk = tk
        self._ui_thread = threading.get_ident()
        self._queue = ThreadSafePresentationQueue(self._ui_thread)
        self._poll_interval_ms = poll_interval_ms
        self._closed = False
        self._last_status_print = 0.0
        self._root = tk.Tk()
        self._root.overrideredirect(True)
        self._root.attributes("-topmost", True)
        self._screen_width = self._root.winfo_screenwidth()
        self._screen_height = self._root.winfo_screenheight()
        self._root.geometry(f"28x28+{self._screen_width - 44}+15")
        self._root.configure(bg="black")
        self._canvas = tk.Canvas(
            self._root,
            width=28,
            height=28,
            bg="black",
            highlightthickness=0,
        )
        self._canvas.pack()
        self._dot = self._canvas.create_oval(4, 4, 24, 24, fill="#FF0000", outline="")

    @property
    def screen_size(self) -> tuple[int, int]:
        self._assert_ui_thread()
        return self._screen_width, self._screen_height

    def post(self, event: PresentationEvent) -> None:
        self._queue.post(event)

    def run(self) -> None:
        self._assert_ui_thread()
        self._root.after(self._poll_interval_ms, self._poll)
        self._root.mainloop()

    def _poll(self) -> None:
        self._assert_ui_thread()
        if self._closed:
            return
        if not self._root.winfo_exists():
            self._closed = True
            return
        self._queue.drain(self._handle_event)
        if not self._closed and self._root.winfo_exists():
            self._root.after(self._poll_interval_ms, self._poll)

    def _handle_event(self, event: PresentationEvent) -> None:
        self._assert_ui_thread()
        if event.kind == "status":
            if not isinstance(event.payload, RunnerStatus):
                raise TypeError("status presentation event has an invalid payload")
            status = event.payload
            color = "#00FF00" if status.active else "#FF0000"
            self._canvas.itemconfig(self._dot, fill=color)
            now = time.monotonic()
            if now - self._last_status_print >= 0.12:
                print(
                    f"Hybrid AGI Online | Active: {status.active} | Score: {status.score:07.1f} "
                    f"| Eps: {status.epsilon:.3f} | Rsn: {status.reason:30s}",
                    end="\r",
                )
                self._last_status_print = now
        elif event.kind == "close":
            self._closed = True
            self._root.destroy()
        else:
            raise ValueError(f"unknown presentation event: {event.kind}")

    def _assert_ui_thread(self) -> None:
        if threading.get_ident() != self._ui_thread:
            raise RuntimeError("Tk presentation runtime used outside its UI thread")
