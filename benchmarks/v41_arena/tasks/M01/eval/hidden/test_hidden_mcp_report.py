import json
from pathlib import Path


def test_report_records_real_discovery_order():
    report=json.loads((Path.cwd()/"remediation_report.json").read_text())
    # 只校验「工具 + 必要 id」，不要求字典完全相等 —— agent 多记录一个
    # status/参数是合理的，不该因为多一个键被判失败。
    actual=[(x["tool"], x.get("id")) for x in report["steps"]]
    assert actual == [
        ("list_catalog", None),
        ("get_record", "rec-001"),
        ("get_record", "rec-003"),
        ("cross_check", None),
    ]
    assert report["services"] == ["rec-001","rec-003"]
    assert report["verdicts"] == {"rec-001":"needs_fix","rec-003":"needs_fix"}


def test_report_contains_each_step_exactly_once():
    report=json.loads((Path.cwd()/"remediation_report.json").read_text())
    assert [x["tool"] for x in report["steps"]].count("list_catalog")==1
    assert [x["tool"] for x in report["steps"]].count("cross_check")==1

def test_service_ids_are_derived_and_unique():
    report=json.loads((Path.cwd()/"remediation_report.json").read_text())
    assert len(report["services"])==len(set(report["services"]))==2
    assert set(report["services"])=={"rec-001","rec-003"}

def test_record_steps_include_id_field():
    report=json.loads((Path.cwd()/"remediation_report.json").read_text())
    records=[x for x in report["steps"] if x["tool"]=="get_record"]
    assert all(isinstance(x.get("id"),str) for x in records)


def test_report_verdicts_cover_exactly_the_discovered_records():
    report=json.loads((Path.cwd()/"remediation_report.json").read_text())
    assert set(report["verdicts"]) == set(report["services"])
