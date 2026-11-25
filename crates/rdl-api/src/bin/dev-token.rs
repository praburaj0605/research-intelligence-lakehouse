//! Mint a development JWT. Refuses to run unless RDL_ENV=dev.
//! Usage: RDL_ENV=dev RDL_AUTH__HS256_SECRET=... cargo run -p rdl-api --bin dev-token -- <subject> [email]

use rdl_api::auth::{DevClaims, mint_dev_token};

fn main() -> anyhow::Result<()> {
    if std::env::var("RDL_ENV").as_deref() != Ok("dev") {
        anyhow::bail!("dev-token only runs with RDL_ENV=dev");
    }
    let mut args = std::env::args().skip(1);
    let sub = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("usage: dev-token <subject> [email]"))?;
    let email = args.next().unwrap_or_else(|| format!("{sub}@example.org"));
    let secret = std::env::var("RDL_AUTH__HS256_SECRET")?;
    let iss = std::env::var("RDL_AUTH__ISSUER").unwrap_or_else(|_| "rdl-dev".into());
    let aud = std::env::var("RDL_AUTH__AUDIENCE").unwrap_or_else(|_| "rdl-api".into());
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        + 8 * 3600;
    let claims = DevClaims {
        sub: &sub,
        iss: &iss,
        aud: &aud,
        exp,
        email: Some(&email),
    };
    println!("{}", mint_dev_token(&secret, &claims)?);
    Ok(())
}
