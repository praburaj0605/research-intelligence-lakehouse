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
        /// Root of tenant prefixes in the warehouse, e.g. `s3://rdl`,
        /// `abfss://rdl@account.dfs.core.windows.net` or `gs://rdl`. Its scheme
        /// picks the storage the lake reads with (EN-3.1/3.2, TD-053); unset = S3.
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
                    .with_storage_factory(Arc::new(storage_for(table_root.as_deref())?))
                    .load("rdl", props)
                    .await?;
                Ok(Some(Lake::new(Arc::new(catalog), table_root.clone())))
            }
        }
    }
}

/// The storage the lake uses for table files, from the table root's scheme.
/// Credentials always come from the catalog (vended per table, TD-019).
pub(crate) fn storage_for(table_root: Option<&str>) -> LakeResult<OpenDalStorageFactory> {
    let scheme = table_root.and_then(|r| r.split_once("://")).map(|(s, _)| s);
    Ok(match scheme {
        None | Some("s3" | "s3a") => OpenDalStorageFactory::S3 {
            customized_credential_load: None,
        },
        Some("abfss" | "abfs" | "wasbs") => OpenDalStorageFactory::Azdls,
        Some("gs") => OpenDalStorageFactory::Gcs,
        Some(other) => {
            return Err(LakeError::Config(format!(
                "lake.table_root: unsupported storage scheme {other}:// (use s3://, abfss:// or gs://)"
            )));
        }
    })
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn the_table_root_picks_the_storage() {
        let kind = |r: Option<&str>| storage_for(r).map(|f| format!("{f:?}"));
        assert!(kind(None).unwrap().starts_with("S3"));
        assert!(kind(Some("s3://rdl")).unwrap().starts_with("S3"));
        assert_eq!(
            kind(Some("abfss://rdl@acct.dfs.core.windows.net")).unwrap(),
            "Azdls"
        );
        assert_eq!(kind(Some("gs://rdl")).unwrap(), "Gcs");
        assert!(storage_for(Some("file:///etc")).is_err());
        assert!(storage_for(Some("hdfs://x")).is_err());
    }
}
