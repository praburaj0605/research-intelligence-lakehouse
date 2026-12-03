//! Statistical runs (M5, TD-028).
//!
//! A run names one allow-listed analysis and its parameters. The input is
//! built by the same read-only, snapshot-pinned query path as user SQL
//! (TD-020), written to Parquet, and handed to the Python engine
//! (`services/stats`, module `rdl_stats`) in a child process with a clean
//! environment, its own empty working directory, resource limits and a wall
//! clock deadline. No code from a request or a model is ever executed.

pub mod sandbox;
use rdl_core::{ProjectId, TenantScope};
use rdl_db::{StatsOutcome, StatsRun};
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_lake::Lake;
use rdl_lake::query::{QueryError, QueryLimits};
use rdl_storage::{ObjectKey, Storage, Zone};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

/// Largest engine response accepted (results carry tables and figure data).
const MAX_OUTPUT: u64 = 32 << 20;
const MAX_NAME: usize = 128;

/// Statistics engine settings (`RDL_STATS__*`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct StatsSettings {
    /// Statistical runs are accepted and the worker handles `stats.run`.
    pub enabled: bool,
    /// Python interpreter with `rdl_stats` and the pinned libraries installed.
    pub python: String,
    pub timeout_secs: u64,
    pub max_memory_mb: u64,
    /// Larger inputs are refused rather than silently truncated.
    pub max_input_rows: usize,
    /// This worker runs statistical jobs only (the separate engine container).
    pub dedicated: bool,
    /// Confine the engine with Landlock (KI-027). `required` refuses to run
    /// without at least the filesystem sandbox; `off` is for dev and test only.
    pub sandbox: SandboxMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SandboxMode {
    #[default]
    Required,
    Off,
}

impl Default for StatsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            python: "python3".into(),
            timeout_secs: 300,
            max_memory_mb: 2048,
            max_input_rows: 1_000_000,
            dedicated: false,
            sandbox: SandboxMode::Required,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum SpecError {
    #[error("{0}")]
    Invalid(String),
}

fn name(params: &serde_json::Value, key: &str) -> Result<Option<String>, SpecError> {
    match &params[key] {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) if !s.is_empty() && s.len() <= MAX_NAME => Ok(Some(s.clone())),
        _ => Err(SpecError::Invalid(format!("{key} must be a column name."))),
    }
}

fn required(params: &serde_json::Value, key: &str) -> Result<String, SpecError> {
    name(params, key)?.ok_or_else(|| SpecError::Invalid(format!("{key} is required.")))
}

fn names(params: &serde_json::Value, key: &str) -> Result<Option<Vec<String>>, SpecError> {
    match &params[key] {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Array(a) if a.len() <= 64 => a
            .iter()
            .map(|v| match v.as_str() {
                Some(s) if !s.is_empty() && s.len() <= MAX_NAME => Ok(s.to_string()),
                _ => Err(SpecError::Invalid(format!("{key} must list column names."))),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err(SpecError::Invalid(format!("{key} must list column names."))),
    }
}

/// The columns an analysis reads (`None` = every column), validated by shape.
/// The engine validates meaning (types, levels); this decides what the input query selects.
pub fn input_columns(
    analysis: &str,
    params: &serde_json::Value,
) -> Result<Option<Vec<String>>, SpecError> {
    if !params.is_object() {
        return Err(SpecError::Invalid("params must be an object.".into()));
    }
    let cols = match analysis {
        "describe" => return names(params, "columns").map(|c| c.filter(|c| !c.is_empty())),
        "correlation" => vec![required(params, "x")?, required(params, "y")?],
        "ttest" => match params["kind"].as_str().unwrap_or("two_sample") {
            "two_sample" => vec![required(params, "value")?, required(params, "group")?],
            "paired" => vec![required(params, "x")?, required(params, "y")?],
            "one_sample" => vec![required(params, "x")?],
            _ => {
                return Err(SpecError::Invalid(
                    "kind must be two_sample, paired or one_sample.".into(),
                ));
            }
        },
        "chisquare" => vec![required(params, "row")?, required(params, "col")?],
        "anova" => vec![required(params, "value")?, required(params, "group")?],
        "regression" => {
            let mut c = vec![required(params, "outcome")?];
            c.extend(
                names(params, "predictors")?
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| SpecError::Invalid("predictors is required.".into()))?,
            );
            c
        }
        other => return Err(SpecError::Invalid(format!("Unknown analysis {other}."))),
    };
    let mut seen = Vec::new();
    for c in cols {
        if !seen.contains(&c) {
            seen.push(c);
        }
    }
    Ok(Some(seen))
}

fn quote(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// The input query: the needed columns of one project table.
pub fn input_sql(table: &str, columns: Option<&[String]>) -> String {
    let select = match columns {
        Some(c) if !c.is_empty() => c.iter().map(|c| quote(c)).collect::<Vec<_>>().join(", "),
        _ => "*".into(),
    };
    format!("SELECT {select} FROM {}", quote(table))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Where a run's input is kept (reproducibility bundle, CSV download).
pub fn input_key(
    scope: &TenantScope,
    project: ProjectId,
    run: Uuid,
) -> Result<ObjectKey, rdl_storage::StorageError> {
    ObjectKey::new(
        scope,
        project,
        Zone::Artifacts,
        &format!("stats-runs/{run}/input.parquet"),
    )
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("the analysis did not finish within its time limit")]
    Timeout,
    #[error("the statistics engine could not run: {0}")]
    Failed(String),
}

/// What the engine returned.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineOutput {
    Ok {
        result: serde_json::Value,
        engine: serde_json::Value,
    },
    Err {
        code: String,
        message: String,
        engine: serde_json::Value,
    },
}

/// Run the engine on one request. The child gets an empty environment
/// (plus thread and limit settings, and the worker's loader path), an empty working directory, no stdin
/// beyond the request, and is killed at the deadline.
pub async fn run_engine(
    settings: &StatsSettings,
    request: &serde_json::Value,
) -> Result<EngineOutput, EngineError> {
    let fail = |e: std::io::Error| EngineError::Failed(e.to_string());
    let work = tempfile::tempdir().map_err(fail)?;
    let mut cmd = tokio::process::Command::new(&settings.python);
    cmd.args(["-I", "-m", "rdl_stats"])
        .env_clear()
        .env("PYTHONHASHSEED", "0")
        .env("OPENBLAS_NUM_THREADS", "1")
        .env("OMP_NUM_THREADS", "1")
        .env("MKL_NUM_THREADS", "1")
        .env(
            "RDL_STATS_MAX_MEMORY_MB",
            settings.max_memory_mb.to_string(),
        )
        .env("RDL_STATS_CPU_SECONDS", settings.timeout_secs.to_string())
        .current_dir(work.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // A Python built as a shared library (as CI's setup-python is) finds
    // libpython through the loader path. That is the worker's own setting,
    // never request input, so it is passed on.
    if let Some(p) = std::env::var_os("LD_LIBRARY_PATH") {
        cmd.env("LD_LIBRARY_PATH", p);
    }
    let sandbox = match settings.sandbox {
        SandboxMode::Off => None,
        SandboxMode::Required => Some(
            sandbox::Sandbox::build(
                &settings.python,
                request["input"].as_str().map(std::path::Path::new),
            )
            .map_err(|e| {
                EngineError::Failed(format!("the engine sandbox could not be set up: {e}"))
            })?,
        ),
    };
    if let Some(s) = &sandbox {
        let fd = s.fd();
        // SAFETY: the closure runs in the child between fork and exec and
        // only makes async-signal-safe system calls (see sandbox.rs).
        #[allow(unsafe_code)]
        unsafe {
            cmd.pre_exec(move || sandbox::Sandbox::restrict_child(fd));
        }
    }
    let mut child = cmd.spawn().map_err(fail)?;
    let sandboxed = sandbox.as_ref().map(|s| s.description.clone());
    drop(sandbox);
    let body = serde_json::to_vec(request).map_err(|e| EngineError::Failed(e.to_string()))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| EngineError::Failed("no stdin".into()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| EngineError::Failed("no stdout".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| EngineError::Failed("no stderr".into()))?;
    let io = async {
        // An engine may answer (e.g. reject the request) without reading all
        // of it; a closed stdin is not a failure, its response still counts.
        match stdin.write_all(&body).await {
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            r => r?,
        }
        drop(stdin);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut so = (&mut stdout).take(MAX_OUTPUT + 1);
        let mut se = (&mut stderr).take(64 << 10);
        let (a, b) = tokio::join!(so.read_to_end(&mut out), se.read_to_end(&mut err));
        a?;
        b?;
        let status = child.wait().await?;
        Ok::<_, std::io::Error>((status, out, err))
    };
    let (status, out, err) =
        match tokio::time::timeout(Duration::from_secs(settings.timeout_secs), io).await {
            Err(_) => return Err(EngineError::Timeout),
            Ok(r) => r.map_err(fail)?,
        };
    if !err.is_empty() {
        tracing::warn!(stderr = %String::from_utf8_lossy(&err).chars().take(4000).collect::<String>(), "statistics engine stderr");
    }
    if out.len() as u64 > MAX_OUTPUT {
        return Err(EngineError::Failed("the result is too large".into()));
    }
    let v: serde_json::Value = serde_json::from_slice(&out)
        .map_err(|_| EngineError::Failed(format!("no valid response (exit status {status})")))?;
    let mut engine = v["engine"].clone();
    // Recorded with each run: how the engine was confined.
    if let Some(m) = engine.as_object_mut() {
        m.insert(
            "sandbox".into(),
            sandboxed.map_or(serde_json::Value::Null, serde_json::Value::String),
        );
    }
    if v["ok"] == true {
        Ok(EngineOutput::Ok {
            result: v["result"].clone(),
            engine,
        })
    } else {
        Ok(EngineOutput::Err {
            code: v["error"]["code"]
                .as_str()
                .unwrap_or("analysis_failed")
                .chars()
                .take(64)
                .collect(),
            message: v["error"]["message"]
                .as_str()
                .unwrap_or("The analysis failed.")
                .chars()
                .take(1000)
                .collect(),
            engine,
        })
    }
}

/// SHA-256 of the canonical JSON of a result (object keys sorted).
pub fn output_hash(result: &serde_json::Value) -> String {
    // serde_json's default map is ordered by key, so serialization is canonical.
    sha256_hex(&serde_json::to_vec(result).unwrap_or_default())
}

/// A Python script that reproduces a run from its input (US-8.7).
pub fn reproduction_script(run: &StatsRun) -> String {
    let params = serde_json::to_string_pretty(&run.params).unwrap_or_else(|_| "{}".into());
    let snapshots = run
        .snapshots
        .as_ref()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "(not built yet)".into());
    let engine = run
        .engine
        .as_ref()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "(not run yet)".into());
    let sql = run.sql_text.replace('\n', " ");
    format!(
        r#"# Reproduces statistical run {id} ({analysis}).
#
# Input:     {sql}
# Snapshots: {snapshots}
# Engine:    {engine}
# Output SHA-256 of the result JSON: {hash}
#
# 1. Download the input of this run as CSV (or rerun it on the platform).
# 2. Install the engine at the same versions: pip install -r services/stats/requirements.lock ./services/stats
# 3. Run: python reproduce_{id}.py input.csv
import hashlib
import json
import sys

import numpy as np
import pandas as pd

from rdl_stats.analyses import ANALYSES

PARAMS = json.loads(r"""{params}""")
SEED = {seed}

df = pd.read_parquet(sys.argv[1]) if sys.argv[1].endswith(".parquet") else pd.read_csv(sys.argv[1])
result = ANALYSES["{analysis}"](df, PARAMS, np.random.default_rng(SEED))
print(result["summary"])
for table in result["tables"]:
    print()
    print(table["name"])
    print(pd.DataFrame(table["rows"], columns=table["columns"]).to_string(index=False))
"#,
        id = run.id,
        analysis = run.analysis,
        hash = run.output_sha256.as_deref().unwrap_or("(not run yet)"),
        seed = run.seed,
    )
}

pub fn register(
    worker: &mut Worker,
    storage: Storage,
    lake: Lake,
    settings: StatsSettings,
    limits: QueryLimits,
) {
    worker.register(rdl_db::STATS_JOB_KIND, move |ctx| {
        let (storage, lake, settings) = (storage.clone(), lake.clone(), settings.clone());
        async move { run(ctx, storage, lake, settings, limits).await }
    });
}

struct Failure {
    code: String,
    message: String,
}

fn failure(code: &str, message: impl Into<String>) -> Failure {
    Failure {
        code: code.into(),
        message: message.into().chars().take(1000).collect(),
    }
}

async fn run(
    ctx: JobContext,
    storage: Storage,
    lake: Lake,
    settings: StatsSettings,
    limits: QueryLimits,
) -> Result<serde_json::Value, JobError> {
    let run_id = ctx.job.payload["stats_run_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| JobError::permanent("job payload has no stats_run_id"))?;
    let retry = |what: &'static str| {
        move |e: rdl_db::DbError| {
            tracing::warn!(error = %e, "{what}");
            JobError::retryable(what)
        }
    };
    let run = ctx
        .db
        .start_stats_run(&ctx.scope, run_id)
        .await
        .map_err(retry("could not load the stats run"))?;
    if run.status != "running" {
        return Ok(serde_json::json!({ "stats_run_id": run_id, "status": run.status }));
    }
    let started = Instant::now();
    let project = ProjectId(run.project_id);
    let pins: HashMap<String, String> =
        serde_json::from_value(run.pins.clone()).unwrap_or_default();
    let limits = QueryLimits {
        max_rows: settings.max_input_rows,
        ..limits
    };
    let mut snapshots = None;
    let mut input_rows = None;
    let mut stored_key = None;
    let outcome: Result<(serde_json::Value, serde_json::Value), (Failure, Option<serde_json::Value>)> = async {
        let tables = rdl_lake::runs::project_tables(&ctx.db, &ctx.scope, project, &pins).await.map_err(|e| (query_failure(&e), None))?;
        let table = tables
            .iter()
            .find(|t| t.alias == run.table_alias)
            .ok_or_else(|| (failure("query_rejected", format!("No table named {} in this project.", run.table_alias)), None))?;
        snapshots = Some(serde_json::json!({ table.alias.clone(): table.snapshot_id.to_string() }));
        let only = [table.clone()];
        let dir = tempfile::tempdir().map_err(|e| (failure("internal", e.to_string()), None))?;
        let path = dir.path().join("input.parquet");
        let stored = lake.query_to_parquet(&only, &run.sql_text, limits, &path).await.map_err(|e| (query_failure(&e), None))?;
        if stored.truncated {
            return Err((
                failure("input_too_large", format!("The input has more than {} rows; filter it or ask an admin to raise the limit.", settings.max_input_rows)),
                None,
            ));
        }
        input_rows = Some(stored.rows as i64);
        let request = serde_json::json!({ "analysis": run.analysis, "params": run.params, "input": path, "seed": run.seed });
        let out = run_engine(&settings, &request).await.map_err(|e| match e {
            EngineError::Timeout => (failure("analysis_timeout", e.to_string()), None),
            EngineError::Failed(m) => {
                tracing::warn!(error = %m, "statistics engine failed");
                (failure("engine_failed", "The statistics engine could not run the analysis."), None)
            }
        })?;
        match out {
            EngineOutput::Err { code, message, engine } => Err((failure(&code, message), Some(engine))),
            EngineOutput::Ok { result, engine } => {
                let key = input_key(&ctx.scope, project, run_id).map_err(|e| (failure("internal", e.to_string()), None))?;
                let bytes = tokio::fs::read(&path).await.map_err(|e| (failure("internal", e.to_string()), None))?;
                storage.put(&key, bytes.into()).await.map_err(|e| (failure("internal", format!("could not store the input: {e}")), None))?;
                stored_key = Some(key.as_str().to_string());
                Ok((result, engine))
            }
        }
    }
    .await;
    let elapsed_ms = Some(started.elapsed().as_millis() as i64);
    let o = match outcome {
        Ok((result, engine)) => StatsOutcome {
            status: "succeeded",
            output_sha256: Some(output_hash(&result)),
            result: Some(result),
            engine: Some(engine),
            snapshots,
            input_rows,
            input_key: stored_key,
            elapsed_ms,
            ..Default::default()
        },
        Err((f, engine)) => StatsOutcome {
            status: "failed",
            error_code: Some(f.code),
            error_message: Some(f.message),
            engine,
            snapshots,
            input_rows,
            elapsed_ms,
            ..Default::default()
        },
    };
    ctx.db
        .finish_stats_run(&ctx.scope, run_id, &o)
        .await
        .map_err(retry("could not record the stats result"))?;
    Ok(
        serde_json::json!({ "stats_run_id": run_id, "status": o.status, "output_sha256": o.output_sha256 }),
    )
}

fn query_failure(e: &QueryError) -> Failure {
    let message = match e {
        QueryError::Internal(m) => {
            tracing::warn!(error = %m, "stats input query failed");
            "The input could not be read.".to_string()
        }
        other => other.to_string(),
    };
    failure(rdl_lake::runs::error_code(e), message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn columns_by_analysis() {
        assert_eq!(
            input_columns("ttest", &json!({"value": "score", "group": "school"})).unwrap(),
            Some(vec!["score".into(), "school".into()])
        );
        assert_eq!(
            input_columns("ttest", &json!({"kind": "paired", "x": "a", "y": "b"})).unwrap(),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(input_columns("describe", &json!({})).unwrap(), None);
        assert_eq!(
            input_columns(
                "regression",
                &json!({"outcome": "y", "predictors": ["x", "y", "z"]})
            )
            .unwrap(),
            Some(vec!["y".into(), "x".into(), "z".into()])
        );
        assert!(input_columns("regression", &json!({"outcome": "y"})).is_err());
        assert!(input_columns("correlation", &json!({"x": 1, "y": "b"})).is_err());
        assert!(input_columns("shell", &json!({})).is_err());
        assert!(input_columns("describe", &json!([])).is_err());
    }

    #[test]
    fn identifiers_are_quoted() {
        assert_eq!(
            input_sql("visits", Some(&["score".into(), "a\"; DROP".into()])),
            r#"SELECT "score", "a""; DROP" FROM "visits""#
        );
        assert_eq!(input_sql("visits", None), r#"SELECT * FROM "visits""#);
        // The quoted text stays one identifier: the read-only checker accepts it as a single query.
        rdl_lake::query::check_sql(&input_sql("t", Some(&["x\"); DELETE FROM t; --".into()])))
            .unwrap();
    }

    #[test]
    fn hash_is_canonical() {
        let a: serde_json::Value = serde_json::from_str(r#"{"b": 1, "a": [2.5, null]}"#).unwrap();
        let b: serde_json::Value = serde_json::from_str(r#"{"a": [2.5, null], "b": 1}"#).unwrap();
        assert_eq!(output_hash(&a), output_hash(&b));
    }
}
