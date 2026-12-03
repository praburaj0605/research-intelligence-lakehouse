//! Search datasets by meaning (US-5.6, TD-068). Word matches come from
//! Postgres full text; when the tenant has the AI copilot on and its
//! provider has an embedding model, tables are also ranked by how close
//! their description is in meaning to the search, and the two lists are
//! blended. Any failure of the provider leaves the word matches alone.

use crate::AppState;
use rdl_ai::embed::{BATCH, EmbedKind, Embedder, describe, similarity, text_hash};
use rdl_core::{ProjectId, TenantScope};
use rdl_db::{DatasetSearchHit, NewTableEmbedding};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Tables (re-)embedded in one search at most; the rest follow in later searches.
const EMBED_PER_SEARCH: usize = 128;
/// Below this cosine, a table is not similar enough to show.
const MIN_SIMILARITY: f32 = 0.3;
/// Nor further than this below the best match.
const MAX_GAP: f32 = 0.25;
/// The whole meaning step, embedding included.
const BUDGET: Duration = Duration::from_secs(15);

/// The embedder per provider name ("" is the deployment default), built once.
pub fn embedders(settings: &crate::config::Settings) -> HashMap<String, Arc<dyn Embedder>> {
    let named = settings
        .ai_providers
        .iter()
        .map(|(n, s)| (n.clone(), s))
        .chain(std::iter::once((String::new(), &settings.ai)));
    let mut out = HashMap::new();
    for (name, s) in named {
        match s.embedder() {
            Ok(Some(e)) => {
                out.insert(name, e);
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(provider = %name, error = %e, "embedding model unavailable; search by words only")
            }
        }
    }
    out
}

/// Word hits blended with meaning hits, best first.
pub async fn search(
    s: &AppState,
    scope: &TenantScope,
    q: &str,
    project: Option<ProjectId>,
    limit: i64,
) -> Result<Vec<DatasetSearchHit>, crate::error::ApiError> {
    let limit = limit.clamp(1, 100);
    let words = s.db.search_datasets(scope, q, project, limit).await?;
    let close = match tokio::time::timeout(BUDGET, by_meaning(s, scope, q, project)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "search by meaning failed; words only");
            Vec::new()
        }
        Err(_) => {
            tracing::warn!("search by meaning took too long; words only");
            Vec::new()
        }
    };
    if close.is_empty() {
        return Ok(words);
    }
    // Reciprocal rank fusion of the two lists.
    let mut score: HashMap<Uuid, f32> = HashMap::new();
    for (i, h) in words.iter().enumerate() {
        *score.entry(h.table_id).or_default() += 1.0 / (60.0 + i as f32);
    }
    for (i, (id, _)) in close.iter().enumerate() {
        *score.entry(*id).or_default() += 1.0 / (60.0 + i as f32);
    }
    let sim: HashMap<Uuid, f32> = close.iter().copied().collect();
    let only_meaning: Vec<Uuid> = close
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| !words.iter().any(|h| h.table_id == *id))
        .collect();
    let mut hits = words;
    hits.extend(s.db.dataset_hits(scope, &only_meaning).await?);
    for h in &mut hits {
        h.similarity = sim.get(&h.table_id).copied();
    }
    hits.sort_by(|a, b| score[&b.table_id].total_cmp(&score[&a.table_id]));
    hits.truncate(limit as usize);
    Ok(hits)
}

/// Tables close in meaning to `q`, with their similarity, best first.
async fn by_meaning(
    s: &AppState,
    scope: &TenantScope,
    q: &str,
    project: Option<ProjectId>,
) -> Result<Vec<(Uuid, f32)>, String> {
    // The same consent as the copilot: the tenant turned AI on, with this provider.
    let policy = s.db.ai_policy(scope).await.map_err(|e| e.to_string())?;
    if !policy.enabled || q.trim().is_empty() {
        return Ok(Vec::new());
    }
    let Some(embedder) = s.embedders.get(policy.provider.as_deref().unwrap_or("")) else {
        return Ok(Vec::new());
    };
    let model = embedder.name();
    let rows =
        s.db.tables_for_search(scope, project)
            .await
            .map_err(|e| e.to_string())?;
    let mut have: Vec<(Uuid, Vec<f32>)> = Vec::new();
    let mut stale: Vec<(Uuid, Uuid, String, String)> = Vec::new();
    for r in rows {
        let Some(text) = describe(&r.table, &r.meaning_terms) else {
            continue; // a model may not see this table
        };
        let sha = text_hash(&text);
        match r.embedding {
            Some(v)
                if r.embedding_model.as_deref() == Some(model.as_str())
                    && r.embedding_text_sha256.as_deref() == Some(sha.as_str()) =>
            {
                have.push((r.table.id, v))
            }
            _ => stale.push((r.table.id, r.table.project_id, text, sha)),
        }
    }
    stale.truncate(EMBED_PER_SEARCH);
    for chunk in stale.chunks(BATCH) {
        let texts = chunk.iter().map(|(_, _, t, _)| t.clone()).collect();
        let vectors = embedder
            .embed(texts, EmbedKind::Document)
            .await
            .map_err(|e| e.to_string())?;
        let rows: Vec<NewTableEmbedding> = chunk
            .iter()
            .zip(vectors)
            .map(|((id, project_id, _, sha), v)| NewTableEmbedding {
                table_id: *id,
                project_id: *project_id,
                text_sha256: sha.clone(),
                embedding: v,
            })
            .collect();
        s.db.store_table_embeddings(scope, &model, &rows)
            .await
            .map_err(|e| e.to_string())?;
        have.extend(rows.into_iter().map(|r| (r.table_id, r.embedding)));
    }
    if have.is_empty() {
        return Ok(Vec::new());
    }
    let query = embedder
        .embed(vec![q.to_string()], EmbedKind::Query)
        .await
        .map_err(|e| e.to_string())?
        .pop()
        .ok_or("no vector for the search")?;
    let mut scored: Vec<(Uuid, f32)> = have
        .iter()
        .map(|(id, v)| (*id, similarity(&query, v)))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let best = scored.first().map(|x| x.1).unwrap_or(0.0);
    scored.retain(|(_, sim)| *sim >= MIN_SIMILARITY && *sim >= best - MAX_GAP);
    scored.truncate(100);
    Ok(scored)
}
