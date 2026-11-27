"""Tk widgets for the adaptive sandbox customizer panel."""


def build_customizer_panel(parent, studio):
    import tkinter as tk
    from tkinter import filedialog, ttk

    panel = ttk.LabelFrame(parent, text="Adaptive Runner Studio", padding=12)
    panel.pack(fill="x", padx=4, pady=4)
    readout = ttk.Frame(panel)
    readout.pack(fill="x")
    labels = {}
    captions = (("role", "Resolved role / action"), ("canonical", "Canonical key"),
                ("input", "Input key"), ("timing", "Dwell / interval"),
                ("reward", "Reward"), ("count", "14-D JSONL rows"),
                ("hotkeys", "Arm / shutdown"))
    for index, (name, caption) in enumerate(captions):
        cell = ttk.Frame(readout, padding=(4, 2))
        cell.grid(row=index // 4, column=index % 4, sticky="ew")
        ttk.Label(cell, text=caption).pack(anchor="w")
        labels[name] = ttk.Label(cell, text="—", font=("TkDefaultFont", 10, "bold"))
        labels[name].pack(anchor="w", pady=(2, 0))
        readout.columnconfigure(index % 4, weight=1)

    editor = ttk.Frame(panel, padding=(4, 12, 4, 6))
    editor.pack(fill="x")
    fields = [row["field"] for row in studio.rows]
    selected = tk.StringVar(value=fields[0])
    key_value = tk.StringVar(value=studio.rows[0]["key"])
    last_binding_values = {}
    ttk.Label(editor, text="Binding").grid(row=0, column=0, sticky="w", padx=(0, 6))
    selector = ttk.Combobox(editor, textvariable=selected, values=fields, state="readonly", width=18)
    selector.grid(row=0, column=1, sticky="ew", padx=(0, 10))
    ttk.Label(editor, text="Key").grid(row=0, column=2, sticky="w", padx=(0, 6))
    ttk.Entry(editor, textvariable=key_value, width=16).grid(row=0, column=3, sticky="ew", padx=(0, 10))
    editor.columnconfigure(1, weight=1)
    editor.columnconfigure(3, weight=1)
    buttons = ttk.Frame(panel)
    buttons.pack(fill="x", padx=4)
    banner = tk.Label(panel, text="", anchor="w", justify="left", padx=10, pady=7, wraplength=900)
    banner.pack(fill="x", padx=4, pady=(10, 0))

    def binding_values():
        return {row["field"]: row["key"] for row in studio.rows}

    def sync_selected_binding():
        values = binding_values()
        field = selected.get()
        if field in values:
            key_value.set(values[field])
        last_binding_values.clear()
        last_binding_values.update(values)

    def refresh():
        values = binding_values()
        field = selected.get()
        if field in values and last_binding_values.get(field) != values[field]:
            key_value.set(values[field])
        last_binding_values.clear()
        last_binding_values.update(values)

        summary = studio.summary
        role_names = {"arm_toggle": "Arm hotkey", "shutdown": "Shutdown hotkey",
                      "pointer": "Pointer", "unmapped": "Unmapped key", "noise": "Noise",
                      "capture": "Key capture", "waiting": "Ready"}
        resolved = (f"Action · {summary['action']}" if summary["action"]
                    else role_names.get(summary["role"], summary["role"].replace("_", " ").title()))
        labels["role"].configure(text=resolved)
        labels["canonical"].configure(text=summary["canonical_key"] or "—")
        labels["input"].configure(text=summary["input_key"] or "—")
        dwell, interval = summary["dwell_ms"], summary["interval_ms"]
        labels["timing"].configure(text=f"{dwell if dwell is not None else '—'} / {interval if interval is not None else '—'} ms")
        labels["reward"].configure(text=str(summary["reward"]))
        labels["count"].configure(text=str(summary["jsonl_count"]))
        labels["hotkeys"].configure(text=summary["active_hotkeys"])
        color = {"success": "#1a7f37", "error": "#cf222e", "info": "#1f6feb"}[summary["validation_level"]]
        banner.configure(text=summary["validation_message"], background=color, foreground="white")
        capture.configure(text="Cancel Capture" if summary["capture_target"] else "Capture Key")

    def select_binding(_event=None):
        sync_selected_binding()

    def capture_key():
        if studio.summary["capture_target"]:
            studio.cancel_capture()
        else:
            studio.begin_capture(selected.get())
            capture.focus_set()
        refresh()

    def apply_key():
        if studio.apply_binding(selected.get(), key_value.get()) is not None:
            sync_selected_binding()
        refresh()

    def test_key():
        studio.test_key(key_value.get())
        refresh()

    def reset_keymap():
        studio.reset_default()
        select_binding()
        refresh()

    def load_keymap():
        path = filedialog.askopenfilename(filetypes=(("JSON keymaps", "*.json"), ("All files", "*")))
        if path:
            if studio.load_keymap(path) is not None:
                fields[:] = [row["field"] for row in studio.rows]
                selector.configure(values=fields)
                select_binding()
            refresh()

    def save_keymap():
        path = filedialog.asksaveasfilename(defaultextension=".json", filetypes=(("JSON keymaps", "*.json"),))
        if path:
            studio.save_keymap(path)
            refresh()

    capture = ttk.Button(buttons, text="Capture Key", command=capture_key)
    capture.pack(side="left", padx=(0, 6))
    for title, action in (("Apply", apply_key), ("Test Key", test_key), ("Reset Default", reset_keymap),
                          ("Load JSON...", load_keymap), ("Save JSON...", save_keymap)):
        ttk.Button(buttons, text=title, command=action).pack(side="left", padx=3)
    selector.bind("<<ComboboxSelected>>", select_binding)
    refresh()
    return refresh
