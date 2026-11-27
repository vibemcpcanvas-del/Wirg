"""End-user Tk launcher for the reusable I/O sandbox and keymap studio."""

from io_simulator.gui import SandboxTargetWindow

from ._sandbox_controller import SandboxStudioController
from ._sandbox_view import build_customizer_panel
from .config import default_keymap


class AdaptiveSandboxWindow:
    def __init__(self, *, keymap=None, title="Adaptive Runner Verification Sandbox",
                 ipc_port=None, host="127.0.0.1", state_output=None):
        self.studio = SandboxStudioController(
            default_keymap() if keymap is None else keymap,
            state_output=state_output,
        )
        view = {}

        def on_event(record):
            result = self.studio.handle_event(record)
            if "refresh" in view:
                view["refresh"]()
            return result

        def on_reset(snapshot):
            self.studio.handle_reset(snapshot)
            if "refresh" in view:
                view["refresh"]()

        def panel_hook(parent):
            view["refresh"] = build_customizer_panel(parent, self.studio)

        self.target = SandboxTargetWindow(
            title=title,
            simulator=self.studio.simulator,
            on_event=on_event,
            on_reset=on_reset,
            ipc_port=ipc_port,
            ipc_host=host,
            panel_hook=panel_hook,
        )

    def run(self):
        self.target.run()


def launch_sandbox(*, keymap=None, title="Adaptive Runner Verification Sandbox",
                   ipc_port=None, host="127.0.0.1", state_output=None):
    window = AdaptiveSandboxWindow(
        keymap=keymap, title=title, ipc_port=ipc_port,
        host=host, state_output=state_output,
    )
    window.run()
    return window
