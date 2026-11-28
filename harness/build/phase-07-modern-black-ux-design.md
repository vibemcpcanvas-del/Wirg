# Phase 07 — UX Design & Modern Black Visual Direction

**Status:** `Complete` (Stakeholder-approved)

## Objective

Replace the developer-centric Tkinter interface (`_sandbox_view.py`) with a calm, modern, non-intimidating desktop UX designed for everyday Windows users, while keeping core humanization and fail-closed safety unmistakable.

## Locked Design Decisions

1. **Aesthetic — Ultra-Minimal Modern Black:**
   - Pure matte obsidian surfaces (`#0A0A0B`, `#111113`), 1px hairline dividers (`#26262A`), high-contrast monochrome typography, solid white primary CTA (`Run`, `Apply`).
   - Explicitly reject antivirus/scareware tropes (no shield icons, no "96% score" meters, no loud warning popups, no neon glow halos, no decorative corner dots).
2. **Core Identity Always Active:**
   - Remove redundant ON/OFF toggles for core humanization and safety guards; they operate continuously as the product's baseline identity.
3. **Four Functional Zones (Left Main Canvas) + Monochrome Assistant (Right Drawer):**
   - **Top Bar:** Project tabs (`Default`, `Routine B`, `+`), `Target: Active Window` selector, `Run` / `Pause` controls.
   - **Adapters & Observers Strip:** Four real-time connection tiles (`Visual Observer`, `Sensor Hook`, `Controller Adapter`, `Cadence Monitor`) replacing decorative waveforms.
   - **Keyboard ↔ Target Window Patchbay:** Minimal flat keyboard connected via thin bidirectional arrows (`→ Key Out`, `← Focus / Override In`) to the connected target window.
   - **Behavior Rules & Sliding Input Queue:** Compact rule pills (`D · every 19s`, `UP · min 0.8s`, `+ Add Rule`) above a horizontal right-to-left sliding `Input Queue` (`NEXT` slot highlighted in crisp white, trailing queued keys fading smoothly rightward) and a single quiet monospace footer (`Auto-pause on manual input or mechanical cadence`).
   - **Right Assistant Drawer:** Approval-gated natural-language rule suggestions (`Apply` / `Cancel`) with zero visual clutter.
