"""The process contract: stdin request → canonical JSON on stdout, deterministic."""

import json
from decimal import Decimal
import subprocess
import sys
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

ROOT = Path(__file__).resolve().parents[1]


def call(req: dict) -> bytes:
    p = subprocess.run([sys.executable, "-I", "-m", "rdl_stats"], input=json.dumps(req).encode(), capture_output=True, cwd=ROOT,
                       env={}, timeout=120, check=True)
    return p.stdout


def test_contract_and_determinism(tmp_path):
    path = tmp_path / "in.parquet"
    n = 5000
    pq.write_table(pa.table({"x": [float(i % 97) for i in range(n)], "y": [float((i * 7) % 89) for i in range(n)],
                             "d": pa.array([Decimal(i % 13) / 4 for i in range(n)], pa.decimal128(10, 2))}), path)
    req = {"analysis": "correlation", "params": {"x": "x", "y": "d", "method": "pearson"}, "input": str(path), "seed": 7}
    a, b = call(req), call(req)
    assert a == b, "same request, same bytes"
    out = json.loads(a)
    assert out["ok"] is True
    assert out["engine"]["engine_version"] == "1"
    assert len(out["result"]["figures"][0]["data"]["x"]) == 2000  # sampled for the figure, deterministically
    assert json.dumps(out, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode() == a


def test_errors_are_structured(tmp_path):
    path = tmp_path / "in.parquet"
    pq.write_table(pa.table({"x": [1.0, 2.0]}), path)
    out = json.loads(call({"analysis": "rm -rf", "params": {}, "input": str(path)}))
    assert out["ok"] is False and out["error"]["code"] == "unknown_analysis"
    out = json.loads(call({"analysis": "ttest", "params": {"kind": "one_sample", "x": "y"}, "input": str(path)}))
    assert out["error"]["code"] == "invalid_params"
    out = json.loads(call({"analysis": "describe", "params": {}, "input": str(tmp_path / "missing.parquet")}))
    assert out["error"]["code"] == "analysis_failed"
    assert "Traceback" not in out["error"]["message"]


def test_memory_limit_is_enforced(tmp_path):
    path = tmp_path / "in.parquet"
    pq.write_table(pa.table({"x": [1.0, 2.0, 3.0]}), path)
    req = {"analysis": "describe", "params": {}, "input": str(path)}
    p = subprocess.run([sys.executable, "-I", "-m", "rdl_stats"], input=json.dumps(req).encode(), capture_output=True, cwd=ROOT,
                       env={"RDL_STATS_MAX_MEMORY_MB": "16"}, timeout=60)
    # 16 MB cannot load numpy: the engine fails instead of running unbounded.
    assert p.returncode != 0 or json.loads(p.stdout or b"{}").get("ok") is not True
