//! Throwaway database per test. Migrations run as the admin (owner) role; the
//! returned `Db` connects as a NON-superuser login role in `rdl_app`, so
//! row-level security is genuinely exercised.

use crate::{Db, MIGRATOR};
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection};

pub const APP_LOGIN_ROLE: &str = "rdl_api_test";
pub const WORKER_LOGIN_ROLE: &str = "rdl_worker_test";

fn admin_url() -> String {
    std::env::var("RDL_TEST_ADMIN_URL")
        .unwrap_or_else(|_| "postgres://postgres@127.0.0.1:5432/postgres".into())
}

fn with_db(url: &str, db: &str, user: Option<&str>) -> String {
    let (scheme_and_auth, _) = url.rsplit_once('/').expect("db url has a path");
    let base = match user {
        Some(u) => {
            let (scheme, rest) = scheme_and_auth.split_once("://").expect("scheme");
            let host = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
            format!("{scheme}://{u}:{u}@{host}")
        }
        None => scheme_and_auth.to_string(),
    };
    format!("{base}/{db}")
}

pub struct TestDb {
    pub db: Db,
    /// Connection as a worker login (member of rdl_app AND rdl_worker).
    pub worker: Db,
    pub admin: Db,
    /// Connection as a security-log reader (rdl_security_reader only).
    pub security: Db,
    pub name: String,
}

pub async fn test_db() -> TestDb {
    let admin_url = admin_url();
    let name = format!("rdl_test_{}", uuid::Uuid::now_v7().simple());
    let mut conn = PgConnection::connect(&admin_url)
        .await
        .expect("connect admin; is Postgres running? set RDL_TEST_ADMIN_URL");
    conn.execute(AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .await
        .expect("create db");
    // Cluster-level roles, shared by every test database. Parallel tests race
    // to create them, so each is created on its own and retried until it
    // exists. `rdl_policy` (migration 0018) and `rdl_eraser` (migration 0045) are also
    // created by migrations; creating them here first keeps those migrations from
    // racing across test databases (it failed in CI on a fresh cluster).
    let roles: [(&str, String); 8] = [
        ("rdl_app", "CREATE ROLE rdl_app NOLOGIN NOBYPASSRLS".into()),
        ("rdl_policy", "CREATE ROLE rdl_policy NOLOGIN BYPASSRLS".into()),
        ("rdl_eraser", "CREATE ROLE rdl_eraser NOLOGIN BYPASSRLS".into()),
        ("rdl_security_reader", "CREATE ROLE rdl_security_reader NOLOGIN NOBYPASSRLS".into()),
        (
            "rdl_security_test",
            "CREATE ROLE rdl_security_test LOGIN PASSWORD 'rdl_security_test' NOSUPERUSER NOBYPASSRLS IN ROLE rdl_security_reader".into(),
        ),
        ("rdl_worker", "CREATE ROLE rdl_worker NOLOGIN NOBYPASSRLS".into()),
        (
            WORKER_LOGIN_ROLE,
            format!("CREATE ROLE {WORKER_LOGIN_ROLE} LOGIN PASSWORD '{WORKER_LOGIN_ROLE}' NOSUPERUSER NOBYPASSRLS IN ROLE rdl_app, rdl_worker"),
        ),
        (
            APP_LOGIN_ROLE,
            format!("CREATE ROLE {APP_LOGIN_ROLE} LOGIN PASSWORD '{APP_LOGIN_ROLE}' NOSUPERUSER NOBYPASSRLS IN ROLE rdl_app"),
        ),
    ];
    for (role, create) in roles {
        for attempt in 0.. {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)")
                    .bind(role)
                    .fetch_one(&mut conn)
                    .await
                    .expect("check role");
            if exists {
                break;
            }
            if let Err(e) = conn.execute(AssertSqlSafe(create.clone())).await {
                assert!(attempt < 5, "create role {role}: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
    }
    drop_stale_test_databases(&mut conn).await;
    conn.close().await.ok();

    let owner_url = with_db(&admin_url, &name, None);
    let admin = Db::connect(&owner_url, 2).await.expect("connect test db");
    MIGRATOR.run(admin.pool()).await.expect("migrations");
    let app_url = with_db(&admin_url, &name, Some(APP_LOGIN_ROLE));
    let db = Db::connect(&app_url, 5).await.expect("connect as app role");
    let worker_url = with_db(&admin_url, &name, Some(WORKER_LOGIN_ROLE));
    let worker = Db::connect(&worker_url, 5)
        .await
        .expect("connect as worker role");
    let security = Db::connect(&with_db(&admin_url, &name, Some("rdl_security_test")), 2)
        .await
        .expect("connect as security reader");
    TestDb {
        db,
        worker,
        admin,
        security,
        name,
    }
}

/// Test databases are named with a UUIDv7, which embeds its creation time.
/// Drop those older than an hour so repeated runs don't fill the disk.
async fn drop_stale_test_databases(conn: &mut PgConnection) {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT datname FROM pg_database WHERE datname LIKE 'rdl\\_test\\_%'")
            .fetch_all(&mut *conn)
            .await
            .unwrap_or_default();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    for name in names {
        let Some(hex) = name.strip_prefix("rdl_test_") else {
            continue;
        };
        let Ok(id) = uuid::Uuid::parse_str(hex) else {
            continue;
        };
        let Some((secs, nanos)) = id.get_timestamp().map(|t| t.to_unix()) else {
            continue;
        };
        let created_ms = secs * 1000 + u64::from(nanos) / 1_000_000;
        if now_ms.saturating_sub(created_ms) > 3_600_000 {
            let _ = conn
                .execute(AssertSqlSafe(format!(
                    "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
                )))
                .await;
        }
    }
}
