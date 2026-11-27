from __future__ import annotations

import json

import pytest

from adaptive_runner.integrity_critic import evaluate_delete_pending_lifecycle


def lifecycle(*, delete=False, unlink=False, name_available=True, path_status=None):
    rows = [{"event": "T0_FILE_OPEN", "FILE_OBJECT": "fo-1"}]
    if delete:
        rows.append({"event": "T1_DELETE_MARKED", "FILE_OBJECT": "fo-1"})
    rows.append({"event": "T2_IMAGE_SECTION", "FILE_OBJECT": "fo-1", "CONTROL_AREA": "ca-1"})
    if unlink:
        rows.append({"event": "T3_NAMESPACE_UNLINKED", "FILE_OBJECT": "fo-1", "status": path_status})
    rows.append({"event": "T4_ANOMALOUS_PROCESS", "CONTROL_AREA": "ca-1", "ParentPID": 41,
                 "FileOpenNameAvailable": name_available})
    return rows


def test_clean_lifecycle_has_complete_linkage_and_no_anomaly():
    report = evaluate_delete_pending_lifecycle(lifecycle())
    assert report["decision"] == "clean"
    assert report["linkage_complete"] is True
    assert report["invariants"]["D-01"]["status"] == "pass"
    assert report["invariants"]["D-02"]["status"] == "pass"
    assert report["invariants"]["D-04"]["status"] == "pass"


def test_delete_marked_before_image_section_is_anomalous():
    report = evaluate_delete_pending_lifecycle(lifecycle(delete=True))
    assert report["decision"] == "anomalous"
    assert report["invariants"]["D-01"]["status"] == "violation"
    assert "D-01 invariant violated" in report["fail_closed_reasons"]


def test_unlinked_image_process_without_open_name_is_anomalous():
    report = evaluate_delete_pending_lifecycle(lifecycle(unlink=True, name_available=False))
    assert report["invariants"]["D-02"]["status"] == "violation"


@pytest.mark.parametrize("status", ["STATUS_DELETE_PENDING", "STATUS_OBJECT_NAME_NOT_FOUND"])
def test_path_lookup_failure_does_not_dismiss_correlated_anomaly(status):
    report = evaluate_delete_pending_lifecycle(
        lifecycle(unlink=True, name_available=False, path_status=status)
    )
    assert report["decision"] == "anomalous"
    assert report["invariants"]["D-02"]["status"] == "violation"
    assert report["invariants"]["D-03"]["status"] == "pass"
    assert status in report["path_lookup_failures"]


@pytest.mark.parametrize("field", ["FILE_OBJECT", "CONTROL_AREA", "ParentPID"])
def test_missing_linkage_fails_closed(field):
    rows = lifecycle()
    for row in rows:
        row.pop(field, None)
    report = evaluate_delete_pending_lifecycle(rows)
    assert report["decision"] == "fail_closed"
    assert report["linkage_complete"] is False
    assert report["invariants"]["D-04"]["status"] == "fail_closed"
    assert report["fail_closed_reasons"]


def test_parent_pid_snake_case_alias_is_correlated():
    rows = lifecycle()
    rows[-1]["parent_pid"] = rows[-1].pop("ParentPID")
    assert evaluate_delete_pending_lifecycle(rows)["linkage_complete"] is True


def test_contradictory_file_object_linkage_fails_closed():
    rows = lifecycle()
    rows[1]["FILE_OBJECT"] = "different-file-object"
    report = evaluate_delete_pending_lifecycle(rows)
    assert report["decision"] == "fail_closed"
    assert report["invariants"]["D-04"]["status"] == "fail_closed"


@pytest.mark.parametrize("jsonl", [False, True])
def test_audit_cli_writes_lifecycle_evidence_and_invariants(tmp_path, monkeypatch, jsonl):
    from adaptive_runner import cli

    trace = tmp_path / "behavior.jsonl"
    trace.write_text(json.dumps({"event": "action", "action_id": "WAIT"}) + "\n", encoding="utf-8")
    lifecycle_path = tmp_path / "lifecycle.json"
    events = lifecycle(unlink=True, name_available=False)
    encoded = ("\n".join(json.dumps(row) for row in events) + "\n") if jsonl else json.dumps(events)
    lifecycle_path.write_text(encoded, encoding="utf-8")
    output = tmp_path / "audit.json"
    monkeypatch.setattr(cli.BehaviorModel, "load", lambda *_args, **_kwargs: object())
    monkeypatch.setattr(cli, "evaluate_held_out", lambda *_args, **_kwargs: {"status": "ok"})

    assert cli.main(["--mode", "audit", "--trace", str(trace), "--model", "model.json",
                     "--lifecycle-trace", str(lifecycle_path), "--output", str(output)]) == 0
    report = json.loads(output.read_text(encoding="utf-8"))
    assert report["lifecycle"]["decision"] == "anomalous"
    assert report["lifecycle"]["invariants"]["D-02"]["status"] == "violation"
    assert set(report["lifecycle"]["invariants"]) == {"D-01", "D-02", "D-03", "D-04"}
    assert report["lifecycle"]["evidence"][0]["FILE_OBJECT"] == "fo-1"


def test_audit_cli_surfaces_fail_closed_reasons(tmp_path, monkeypatch):
    from adaptive_runner import cli

    trace = tmp_path / "behavior.jsonl"
    trace.write_text(json.dumps({"event": "action", "action_id": "WAIT"}) + "\n", encoding="utf-8")
    rows = lifecycle()
    rows[0].pop("FILE_OBJECT")
    lifecycle_path = tmp_path / "lifecycle.json"
    lifecycle_path.write_text(json.dumps(rows), encoding="utf-8")
    output = tmp_path / "audit.json"
    monkeypatch.setattr(cli.BehaviorModel, "load", lambda *_args, **_kwargs: object())
    monkeypatch.setattr(cli, "evaluate_held_out", lambda *_args, **_kwargs: {"status": "ok"})

    assert cli.main(["--mode", "audit", "--trace", str(trace), "--model", "model.json",
                     "--lifecycle-trace", str(lifecycle_path), "--output", str(output)]) == 0
    lifecycle_report = json.loads(output.read_text(encoding="utf-8"))["lifecycle"]
    assert lifecycle_report["invariants"]["D-04"]["status"] == "fail_closed"
    assert lifecycle_report["fail_closed_reasons"]
