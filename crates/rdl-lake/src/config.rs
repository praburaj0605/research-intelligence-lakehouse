//! Lake configuration (`RDL_LAKE__*`), TD-019.

use crate::{Lake, LakeError, LakeResult};
use iceberg::CatalogBuilder;
use iceberg_storage_opendal::OpenDalStorageFactory;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Which Iceberg catalog backs the lake.
#[derive(Clone, Default, Deserialize, PartialEq)]
#[serde(tag = "catalog", rename_all = "snake_case")]
pub enum LakeSettings {
    /// No lake: ingestion stops at bronze and no table jobs are queued.
    #[default]
    Disabled,
    /// In-memory catalog over a local directory. Tests and local dev only:
    /// the catalog is lost on restart.
    Memory { root: PathBuf },
    /// Iceberg REST catalog (Lakekeeper). The production setting.
    Rest {
        /// e.g. `http://lakekeeper:8181/catalog`
        uri: String,
        /// Warehouse name in the catalog.
        warehouse: String,
        /// Root of tenant prefixes in the warehouse bucket, e.g. `s3://rdl`.
        #[serde(default)]
        table_root: Option<String>,
        /// Bearer token or OAuth2 `client_id:secret` for the catalog.
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        credential: Option<String>,
        #[serde(default)]
        oauth2_server_uri: Option<String>,
    },
    /// iceberg-rust SQL catalog (fallback, TD-019). Needs feature `sql-catalog`.
    Sql {
        uri: String,
        /// Warehouse URL (`file://…` or `s3://…`).
        warehouse: String,
        /// Extra FileIO properties (e.g. `s3.endpoint`).
        #[serde(default)]
        props: HashMap<String, String>,
    },
}

impl std::fmt::Debug for LakeSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => f.write_str("Disabled"),
            Self::Memory { root } => f.debug_struct("Memory").field("root", root).finish(),
            Self::Rest {
                uri,
                warehouse,
                table_root,
                token,
                credential,
                ..
            } => f
                .debug_struct("Rest")
                .field("uri", uri)
                .field("warehouse", warehouse)
                .field("table_root", table_root)
                .field("token", &token.as_ref().map(|_| "<redacted>"))
                .field("credential", &credential.as_ref().map(|_| "<redacted>"))
                .finish_non_exhaustive(),
            Self::Sql {
                uri: _, warehouse, ..
            } => f
                .debug_struct("Sql")
                .field("uri", &"<redacted>")
                .field("warehouse", warehouse)
                .finish_non_exhaustive(),
        }
    }
}

impl LakeSettings {
    pub fn is_enabled(&self) -> bool {
        !matches!(self, Self::Disabled)
    }

    pub fn is_production_grade(&self) -> bool {
        matches!(self, Self::Rest { .. })
    }

    /// Connect to the catalog. `Ok(None)` when the lake is disabled.
    pub async fn connect(&self) -> LakeResult<Option<Lake>> {
        match self {
            Self::Disabled => Ok(None),
            Self::Memory { root } => {
                std::fs::create_dir_all(root).map_err(|e| LakeError::Config(e.to_string()))?;
                let root =
                    std::fs::canonicalize(root).map_err(|e| LakeError::Config(e.to_string()))?;
                let url = format!("file://{}", root.display());
                let catalog = iceberg::memory::MemoryCatalogBuilder::default()
                    .with_storage_factory(Arc::new(OpenDalStorageFactory::Fs))
                    .load(
                        "rdl",
                        HashMap::from([("warehouse".to_string(), url.clone())]),
                    )
                    .await?;
                Ok(Some(Lake::new(Arc::new(catalog), Some(url))))
            }
            Self::Rest {
                uri,
                warehouse,
                table_root,
                token,
                credential,
                oauth2_server_uri,
            } => {
                let mut props = HashMap::from([
                    ("uri".to_string(), uri.clone()),
                    ("warehouse".to_string(), warehouse.clone()),
                    // TD-019 rule 1: storage access only through credentials the
                    // catalog vends per table; the lake never holds static keys.
                    (
                        "header.X-Iceberg-Access-Delegation".to_string(),
                        "vended-credentials".to_string(),
                    ),
                ]);
                for (k, v) in [
                    ("token", token),
                    ("credential", credential),
                    ("oauth2-server-uri", oauth2_server_uri),
                ] {
                    if let Some(v) = v {
                        props.insert(k.to_string(), v.clone());
                    }
                }
                let catalog = iceberg_catalog_rest::RestCatalogBuilder::default()
                    .with_storage_factory(Arc::new(OpenDalStorageFactory::S3 {
                        customized_credential_load: None,
                    }))
                    .load("rdl", props)
                    .await?;
                Ok(Some(Lake::new(Arc::new(catalog), table_root.clone())))
            }
            #[cfg(feature = "sql-catalog")]
            Self::Sql {
                uri,
                warehouse,
                props,
            } => {
                let mut p = props.clone();
                p.insert("uri".into(), uri.clone());
                p.insert("warehouse".into(), warehouse.clone());
                p.insert(
                    "sql.bind-style".into(),
                    iceberg_catalog_sql::SqlBindStyle::DollarNumeric.to_string(),
                );
                let factory = if warehouse.starts_with("s3://") {
                    OpenDalStorageFactory::S3 {
                        customized_credential_load: None,
                    }
                } else {
                    OpenDalStorageFactory::Fs
                };
                let catalog = iceberg_catalog_sql::SqlCatalogBuilder::default()
                    .with_storage_factory(Arc::new(factory))
                    .load("rdl", p)
                    .await?;
                Ok(Some(Lake::new(Arc::new(catalog), Some(warehouse.clone()))))
            }
            #[cfg(not(feature = "sql-catalog"))]
            Self::Sql { .. } => Err(LakeError::Config(
                "the SQL catalog needs rdl-lake's `sql-catalog` feature".into(),
            )),
        }
    }
}
