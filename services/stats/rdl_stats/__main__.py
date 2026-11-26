"""Entry point: one JSON request on stdin, one canonical JSON response on stdout.

Request:  {"analysis": str, "params": {...}, "input": "<path to Parquet>", "seed": int}
Response: {"ok": true, "result": {...}, "engine": {...}}
       or {"ok": false, "error": {"code": str, "message": str}, "engine": {...}}

Exit code is 0 whenever a response was written; the caller reads `ok`.
"""

from __future__ import annotations

import json
import sys
import traceback


def engine() -> dict:
    import numpy, pandas, pyarrow, scipy, statsmodels

    from . import ENGINE_VERSION

    return {"engine_version": ENGINE_VERSION, "python": sys.version.split()[0], "numpy": numpy.__version__,
            "scipy": scipy.__version__, "statsmodels": statsmodels.__version__, "pandas": pandas.__version__,
            "pyarrow": pyarrow.__version__}


def load(path: str):
    import pyarrow as pa
    import pyarrow.parquet as pq

    table = pq.read_table(path)
    cols = []
    for f in table.schema:
        c = table.column(f.name)
        if pa.types.is_decimal(f.type):
            c = c.cast(pa.float64())
        cols.append(c)
    return pa.table(cols, names=table.schema.names).to_pandas()


def run(req: dict) -> dict:
    import numpy as np

    from .analyses import ANALYSES, AnalysisError

    name = req.get("analysis")
    fn = ANALYSES.get(name) if isinstance(name, str) else None
    if fn is None:
        return {"ok": False, "error": {"code": "unknown_analysis", "message": f"Unknown analysis {name!r}."}}
    params = req.get("params") or {}
    if not isinstance(params, dict):
        return {"ok": False, "error": {"code": "invalid_params", "message": "params must be an object."}}
    seed = req.get("seed", 0)
    if not isinstance(seed, int) or isinstance(seed, bool) or seed < 0:
        return {"ok": False, "error": {"code": "invalid_params", "message": "seed must be a non-negative integer."}}
    try:
        df = load(req["input"])
        return {"ok": True, "result": fn(df, params, np.random.default_rng(seed))}
    except AnalysisError as e:
        return {"ok": False, "error": {"code": e.code, "message": e.message}}


def limit() -> None:
    """Resource limits from the caller, applied before any library loads."""
    import os
    import resource

    mb = int(os.environ.get("RDL_STATS_MAX_MEMORY_MB", "0") or 0)
    cpu = int(os.environ.get("RDL_STATS_CPU_SECONDS", "0") or 0)
    if mb > 0:
        resource.setrlimit(resource.RLIMIT_AS, (mb << 20, mb << 20))
    if cpu > 0:
        resource.setrlimit(resource.RLIMIT_CPU, (cpu, cpu + 5))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    resource.setrlimit(resource.RLIMIT_NOFILE, (min(256, hard if hard > 0 else 256), hard))


def main() -> int:
    limit()
    try:
        req = json.loads(sys.stdin.read())
        if not isinstance(req, dict):
            raise ValueError("request must be a JSON object")
        out = run(req)
    except Exception as e:  # never leak a traceback to the caller; log it to stderr
        traceback.print_exc(file=sys.stderr)
        out = {"ok": False, "error": {"code": "analysis_failed", "message": f"The analysis failed: {type(e).__name__}."}}
    out["engine"] = engine()
    sys.stdout.write(json.dumps(out, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
