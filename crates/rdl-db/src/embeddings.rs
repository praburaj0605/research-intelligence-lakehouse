//! Vectors for searching datasets by meaning (US-5.6, TD-068). The API
//! decides what is embedded and compares vectors; this keeps them, under
//! the same visibility as the tables.

use crate::audit::{self, AuditEvent};
use crate::tables::{DatasetSearchHit, DatasetTable};
use crate::{Db, DbResult};
use rdl_core::{ProjectId, TenantScope};
use uuid::Uuid;

/// Most tables considered in one search (newest first).
pub const MAX_TABLES: i64 = 2000;

/// A table the caller can see, with what was last embedded for it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TableForSearch {
    #[sqlx(flatten)]
    pub table: DatasetTable,
    /// Roles and units of its column meanings (TD-044).
    pub meaning_terms: String,
    pub embedding_model: Option<String>,
    pub embedding_text_sha256: Option<String>,
    pub embedding: Option<Vec<f32>>,
}

pub struct NewTableEmbedding {
    pub table_id: Uuid,
    pub project_id: Uuid,
    pub text_sha256: String,
    pub embedding: Vec<f32>,
}

impl Db {
    pub async fn tables_for_search(
        &self,
        scope: &TenantScope,
        project: Option<ProjectId>,
    ) -> DbResult<Vec<TableForSearch>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as::<_, TableForSearch>(
            "SELECT t.*, e.model AS embedding_model, e.text_sha256 AS embedding_text_sha256, e.embedding
             FROM dataset_tables t
             LEFT JOIN dataset_table_embeddings e ON e.tenant_id = t.tenant_id AND e.table_id = t.id
             WHERE t.tenant_id = $1 AND ($2::uuid IS NULL OR t.project_id = $2)
             ORDER BY t.updated_at DESC LIMIT $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.map(|p| p.as_uuid()))
        .bind(MAX_TABLES)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Keep new vectors; audited `ai.embed_tables` (which provider saw how many tables).
    pub async fn store_table_embeddings(
        &self,
        scope: &TenantScope,
        model: &str,
        rows: &[NewTableEmbedding],
    ) -> DbResult<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut tx = self.tenant_tx(scope).await?;
        for r in rows {
            sqlx::query(
                "INSERT INTO dataset_table_embeddings (tenant_id, table_id, project_id, model, text_sha256, embedding)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (tenant_id, table_id) DO UPDATE
                 SET model = EXCLUDED.model, text_sha256 = EXCLUDED.text_sha256,
                     embedding = EXCLUDED.embedding, updated_at = now()",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(r.table_id)
            .bind(r.project_id)
            .bind(model)
            .bind(&r.text_sha256)
            .bind(&r.embedding)
            .execute(&mut *tx)
            .await?;
        }
        let ev = AuditEvent::success("ai.embed_tables", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "model": model, "tables": rows.len() }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Search hits for tables found by meaning only, in the order given.
    pub async fn dataset_hits(
        &self,
        scope: &TenantScope,
        ids: &[Uuid],
    ) -> DbResult<Vec<DatasetSearchHit>> {
        let mut tx = self.tenant_tx(scope).await?;
        let mut hits = sqlx::query_as::<_, DatasetSearchHit>(
            "SELECT t.id AS table_id, t.project_id, p.title AS project_title, t.dataset_file_id, t.alias, t.title,
                    t.description, t.tags, t.row_count, t.column_count,
                    '{}'::text[] AS matched_columns, 0::real AS rank
             FROM dataset_tables t JOIN projects p ON p.tenant_id = t.tenant_id AND p.id = t.project_id
             WHERE t.tenant_id = $1 AND t.id = ANY($2)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(ids)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        hits.sort_by_key(|h| ids.iter().position(|i| *i == h.table_id));
        Ok(hits)
    }
}
