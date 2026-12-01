"""K-13 Native Rust Self-Calibration contract & parity tests."""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class TestK13NativeSelfCalibration(unittest.TestCase):
    def test_self_calibrate_module_is_exported_in_core_and_desktop(self) -> None:
        core_lib = (ROOT / "crates/adaptive-core/src/lib.rs").read_text(encoding="utf-8")
        tauri_lib = (ROOT / "desktop/src-tauri/src/lib.rs").read_text(encoding="utf-8")
        self.assertIn("pub mod self_calibrate;", core_lib)
        self.assertIn("pub use adaptive_core::self_calibrate;", tauri_lib)

    def test_manifest_fields_match_python_self_calibrate_v3_contract(self) -> None:
        rust_src = (ROOT / "crates/adaptive-core/src/self_calibrate.rs").read_text(encoding="utf-8")
        for field in (
            "architecture",
            "param_count",
            "precision",
            "artifact_file",
            "artifact_bytes",
            "artifact_sha256",
            "min_samples_required",
            "user_film_embedding",
            "lora_merged",
            "film_loss_before",
            "film_loss_after",
            "pointer_closed_loop_params",
        ):
            self.assertIn(f"pub {field}:", rust_src, f"Missing manifest field in Rust: {field}")

    def test_synthetic_provenance_fail_closed_and_atomic_rollback_present(self) -> None:
        rust_src = (ROOT / "crates/adaptive-core/src/self_calibrate.rs").read_text(encoding="utf-8")
        self.assertIn("rejected_synthetic", rust_src)
        self.assertIn("atomic_write_with_rollback", rust_src)
        self.assertIn("rollback_from_prev", rust_src)
        self.assertIn("sync_all", rust_src)


if __name__ == "__main__":
    unittest.main()
