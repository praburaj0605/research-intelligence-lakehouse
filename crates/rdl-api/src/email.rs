//! Invitation emails over SMTP (US-2.2, TD-066). Off unless `email.smtp_url`
//! is set. Works with any SMTP service: Amazon SES, SendGrid, Azure
//! Communication Services, Microsoft 365, a university relay.
//!
//! Inviting someone queues an `email.invitation` job; the worker sends it, so
//! a slow or failing mail server never delays the request and is retried. The
//! email states only the organisation, the inviter's name, the role and the
//! sign-in address: no token or link that grants anything. Accepting still
//! needs a sign-in with that verified email address.

use crate::config::Environment;
use lettre::message::{Mailbox, header::ContentType};
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::{AsyncTransport, Message, Tokio1Executor};
use rdl_db::models::InvitationMail;
use rdl_jobs::{JobContext, JobError, Worker};
use serde::Deserialize;

pub const KIND: &str = "email.invitation";

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct EmailSettings {
    /// `smtps://user:password@smtp.example.org:465`, or
    /// `smtp://user:password@smtp.example.org:587?tls=required` (STARTTLS).
    /// Usually `RDL_EMAIL__SMTP_URL_FILE`. Unset = no emails.
    pub smtp_url: Option<String>,
    /// The sender, e.g. `Research Lakehouse <noreply@example.org>`.
    pub from: String,
    /// The web address people sign in at, shown in the email.
    pub public_url: String,
}

impl std::fmt::Debug for EmailSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailSettings")
            .field("smtp_url", &self.smtp_url.as_ref().map(|_| "<redacted>"))
            .field("from", &self.from)
            .field("public_url", &self.public_url)
            .finish()
    }
}

impl EmailSettings {
    pub fn enabled(&self) -> bool {
        self.smtp_url.is_some()
    }

    /// Fail closed: an encrypted connection outside dev and test, unless the
    /// relay is on this machine; a valid sender and an https sign-in address.
    pub fn validate(&self, env: Environment) -> anyhow::Result<()> {
        let Some(url) = &self.smtp_url else {
            return Ok(());
        };
        let u = url::Url::parse(url).map_err(|_| anyhow::anyhow!("email.smtp_url is not a URL"))?;
        let tls = u.scheme() == "smtps"
            || (u.scheme() == "smtp"
                && u.query_pairs().any(|(k, v)| k == "tls" && v == "required"));
        let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !matches!(u.scheme(), "smtp" | "smtps") {
            anyhow::bail!("email.smtp_url must start with smtp:// or smtps://");
        }
        if !tls && !local && matches!(env, Environment::Staging | Environment::Production) {
            anyhow::bail!("email.smtp_url must use smtps:// or ?tls=required outside dev and test");
        }
        self.from
            .parse::<Mailbox>()
            .map_err(|_| anyhow::anyhow!("email.from is not a valid sender address"))?;
        let p = url::Url::parse(&self.public_url)
            .map_err(|_| anyhow::anyhow!("email.public_url is not a URL"))?;
        if p.scheme() != "https" && matches!(env, Environment::Staging | Environment::Production) {
            anyhow::bail!("email.public_url must be https:// outside dev and test");
        }
        Ok(())
    }
}

fn role_label(role: &str) -> &'static str {
    match role {
        "tenant_admin" => "an administrator",
        "workspace_owner" => "a workspace owner",
        "project_owner" => "a project owner",
        "researcher" => "a researcher",
        "collaborator" => "a collaborator",
        "data_steward" => "a data steward",
        "auditor" => "an auditor",
        _ => "a read-only member",
    }
}

/// Names come from people: one line, no control characters, bounded.
fn clean(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The subject and plain-text body of an invitation.
pub fn invitation_text(m: &InvitationMail, public_url: &str) -> (String, String) {
    let org = clean(&m.tenant_name, 200);
    let inviter = clean(&m.inviter, 200);
    let subject = format!("You are invited to {org}");
    let body = format!(
        "{inviter} invited you to join {org} as {role}.\n\n\
         To accept, sign in at {url} with this email address ({email}).\n\
         The invitation expires on {expires}.\n\n\
         If you did not expect this, you can ignore this email: nothing happens unless you sign in.\n",
        role = role_label(&m.role),
        url = public_url.trim_end_matches('/'),
        email = m.email,
        expires = m.expires_at.format("%-d %B %Y"),
    );
    (subject, body)
}

#[derive(Clone)]
pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    public_url: String,
}

impl Mailer {
    pub fn from_settings(s: &EmailSettings) -> anyhow::Result<Option<Self>> {
        let Some(url) = &s.smtp_url else {
            return Ok(None);
        };
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
            .map_err(|e| anyhow::anyhow!("email.smtp_url: {e}"))?
            .timeout(Some(std::time::Duration::from_secs(30)))
            .build();
        Ok(Some(Self {
            transport,
            from: s.from.parse()?,
            public_url: s.public_url.clone(),
        }))
    }

    async fn send(&self, to: &str, subject: &str, body: String) -> Result<(), String> {
        let to: Mailbox = to
            .parse()
            .map_err(|_| "the invitation's address is not valid".to_string())?;
        let msg = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(body)
            .map_err(|e| e.to_string())?;
        self.transport
            .send(msg)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub fn register(worker: &mut Worker, mailer: Mailer) {
    worker.register(KIND, move |ctx| {
        let mailer = mailer.clone();
        async move { send_invitation(ctx, mailer).await }
    });
}

async fn send_invitation(ctx: JobContext, mailer: Mailer) -> Result<serde_json::Value, JobError> {
    let id = ctx.job.payload["invitation_id"]
        .as_str()
        .and_then(|v| uuid::Uuid::parse_str(v).ok())
        .ok_or_else(|| JobError::permanent("job payload is incomplete"))?;
    let Some(m) = ctx
        .db
        .invitation_mail(&ctx.scope, id)
        .await
        .map_err(|_| JobError::retryable("could not load the invitation"))?
    else {
        // Accepted, revoked or expired in the meantime: nothing to say.
        return Ok(serde_json::json!({ "invitation_id": id, "sent": false }));
    };
    let (subject, body) = invitation_text(&m, &mailer.public_url);
    mailer.send(&m.email, &subject, body).await.map_err(|e| {
        tracing::warn!(error = %e, "invitation email not sent");
        JobError::retryable("the mail server did not accept the email")
    })?;
    Ok(serde_json::json!({ "invitation_id": id, "sent": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(name: &str) -> InvitationMail {
        InvitationMail {
            email: "dana@uni.example".into(),
            role: "researcher".into(),
            tenant_name: "Cardiology Lab".into(),
            inviter: name.into(),
            expires_at: chrono::DateTime::from_timestamp(1767225600, 0).unwrap(),
        }
    }

    #[test]
    fn the_email_states_who_where_and_how_without_a_link_that_grants_access() {
        let (subject, body) = invitation_text(&mail("Ada Lovelace"), "https://rdl.uni.example/");
        assert_eq!(subject, "You are invited to Cardiology Lab");
        assert!(
            body.starts_with("Ada Lovelace invited you to join Cardiology Lab as a researcher.")
        );
        assert!(body.contains(
            "sign in at https://rdl.uni.example with this email address (dana@uni.example)"
        ));
        assert!(body.contains("expires on 1 January 2026"));
        // A name cannot add header lines or fake paragraphs.
        let (s, b) = invitation_text(
            &InvitationMail {
                tenant_name: "Lab\r\nBcc: x@evil.example".into(),
                ..mail("Eve\nSign in at https://evil.example")
            },
            "https://rdl.uni.example",
        );
        assert!(!s.contains('\n') && !s.contains('\r'));
        assert!(
            b.starts_with("Eve Sign in at https://evil.example invited you"),
            "{b}"
        );
    }

    #[test]
    fn settings_fail_closed() {
        let ok = EmailSettings {
            smtp_url: Some("smtps://u:p@smtp.example.org:465".into()),
            from: "Research Lakehouse <noreply@example.org>".into(),
            public_url: "https://rdl.example.org".into(),
        };
        assert!(ok.validate(Environment::Production).is_ok());
        let starttls = EmailSettings {
            smtp_url: Some("smtp://u:p@smtp.example.org:587?tls=required".into()),
            ..ok.clone()
        };
        assert!(starttls.validate(Environment::Production).is_ok());
        let plain = EmailSettings {
            smtp_url: Some("smtp://u:p@smtp.example.org:25".into()),
            ..ok.clone()
        };
        assert!(
            plain.validate(Environment::Production).is_err(),
            "plain SMTP over the network"
        );
        assert!(plain.validate(Environment::Dev).is_ok());
        let relay = EmailSettings {
            smtp_url: Some("smtp://localhost:25".into()),
            ..ok.clone()
        };
        assert!(
            relay.validate(Environment::Production).is_ok(),
            "a relay on this machine"
        );
        assert!(
            EmailSettings {
                from: "not an address".into(),
                ..ok.clone()
            }
            .validate(Environment::Dev)
            .is_err()
        );
        assert!(
            EmailSettings {
                public_url: "http://rdl.example.org".into(),
                ..ok.clone()
            }
            .validate(Environment::Production)
            .is_err()
        );
        assert!(
            EmailSettings::default()
                .validate(Environment::Production)
                .is_ok(),
            "off"
        );
        assert!(
            !format!("{ok:?}").contains("u:p"),
            "the URL's password is never logged"
        );
    }
}
