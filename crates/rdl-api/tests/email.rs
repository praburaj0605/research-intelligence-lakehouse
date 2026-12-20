//! US-2.2 (TD-066): an invitation is emailed through SMTP by the worker, once
//! per hour at most, and not at all once it is accepted.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::{AppState, email::EmailSettings};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": format!("{sub}@example.org"), "email_verified": true, "name": "Ada Lovelace" });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

type Inbox = Arc<Mutex<Vec<(Vec<String>, String)>>>;

/// Just enough of an SMTP server: records each message's recipients and data.
async fn smtp_server() -> (u16, Inbox) {
    let inbox: Inbox = Default::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let keep = inbox.clone();
    tokio::spawn(async move {
        loop {
            let (sock, _) = l.accept().await.unwrap();
            let inbox = keep.clone();
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"220 test ESMTP\r\n").await.unwrap();
                let (mut rcpt, mut data, mut in_data) = (Vec::new(), String::new(), false);
                while let Ok(Some(line)) = lines.next_line().await {
                    if in_data {
                        if line == "." {
                            in_data = false;
                            inbox
                                .lock()
                                .unwrap()
                                .push((std::mem::take(&mut rcpt), std::mem::take(&mut data)));
                            w.write_all(b"250 queued\r\n").await.unwrap();
                        } else {
                            data.push_str(&line);
                            data.push('\n');
                        }
                        continue;
                    }
                    let cmd = line.to_ascii_uppercase();
                    let reply: &[u8] = if cmd.starts_with("EHLO") {
                        b"250 test\r\n"
                    } else if cmd.starts_with("RCPT TO:") {
                        rcpt.push(line[8..].trim().trim_matches(['<', '>']).to_string());
                        b"250 ok\r\n"
                    } else if cmd == "DATA" {
                        in_data = true;
                        b"354 go\r\n"
                    } else if cmd == "QUIT" {
                        w.write_all(b"221 bye\r\n").await.unwrap();
                        break;
                    } else {
                        b"250 ok\r\n"
                    };
                    w.write_all(reply).await.unwrap();
                }
            });
        }
    });
    (port, inbox)
}

async fn work(s: &AppState, t: &rdl_db::testing::TestDb) {
    let mailer = rdl_api::email::Mailer::from_settings(&s.settings.email)
        .unwrap()
        .unwrap();
    let mut w = rdl_jobs::Worker::new(t.worker.clone(), rdl_jobs::WorkerConfig::new("email"));
    rdl_api::email::register(&mut w, mailer);
    while w.run_once().await.unwrap().is_some() {}
}

#[tokio::test]
async fn invitations_are_emailed_once_and_not_after_acceptance() {
    let (port, inbox) = smtp_server().await;
    let t = rdl_db::testing::test_db().await;
    let mut settings = common::settings(dev_auth());
    settings.email = EmailSettings {
        smtp_url: Some(format!("smtp://127.0.0.1:{port}")),
        from: "Research Lakehouse <noreply@example.org>".into(),
        public_url: "https://rdl.example.org".into(),
    };
    let s = AppState::new(t.db.clone(), settings).unwrap();
    let ada = token("em-ada");
    let (_, f) = call(&s, "GET", "/v1/features", Some(&ada), None).await;
    assert_eq!(f["invitation_emails"], true);
    let (_, tenant) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&ada),
        Some(json!({"name": "Cardiology Lab"})),
    )
    .await;
    let members = format!("/v1/tenants/{}/members", tenant["id"].as_str().unwrap());
    let invite = |email: &str| json!({"email": email, "role": "researcher"});

    assert_eq!(
        call(
            &s,
            "POST",
            &members,
            Some(&ada),
            Some(invite("Dana@Uni.Example"))
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    // Sent again within the hour (a double click, an impatient admin): still one email.
    assert_eq!(
        call(
            &s,
            "POST",
            &members,
            Some(&ada),
            Some(invite("dana@uni.example"))
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    work(&s, &t).await;
    {
        let got = inbox.lock().unwrap();
        assert_eq!(got.len(), 1, "one email per invitation per hour");
        let (to, data) = &got[0];
        assert_eq!(to, &["dana@uni.example"]);
        assert!(
            data.contains("Subject: You are invited to Cardiology Lab"),
            "{data}"
        );
        assert!(
            data.contains("invited you to join Cardiology Lab as a researcher."),
            "{data}"
        );
        assert!(data.contains("https://rdl.example.org"), "{data}");
    }

    // Once accepted, a queued email is not sent.
    assert_eq!(
        call(
            &s,
            "POST",
            &members,
            Some(&ada),
            Some(invite("em-bob@example.org"))
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    call(&s, "GET", "/v1/me", Some(&token("em-bob")), None).await;
    work(&s, &t).await;
    assert_eq!(
        inbox.lock().unwrap().len(),
        1,
        "accepted before the worker ran"
    );
}

#[tokio::test]
async fn without_smtp_no_email_job_is_queued() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let ada = token("em-ada2");
    let (_, f) = call(&s, "GET", "/v1/features", Some(&ada), None).await;
    assert_eq!(f["invitation_emails"], false);
    let (_, tenant) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&ada),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = tenant["id"].as_str().unwrap();
    let body = json!({"email": "x@uni.example", "role": "researcher"});
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&ada),
            Some(body)
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let (_, jobs) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/jobs"),
        Some(&ada),
        None,
    )
    .await;
    assert!(!jobs.to_string().contains("email.invitation"), "{jobs}");
    drop(t);
}

#[tokio::test]
async fn provisioning_emails_the_first_admin() {
    let (port, inbox) = smtp_server().await;
    let t = rdl_db::testing::test_db().await;
    let mut settings = common::settings(dev_auth());
    settings.email = EmailSettings {
        smtp_url: Some(format!("smtp://127.0.0.1:{port}")),
        from: "Research Lakehouse <noreply@example.org>".into(),
        public_url: "https://rdl.example.org".into(),
    };
    settings.platform.bootstrap_owner_emails = vec!["em-root@example.org".into()];
    let s = AppState::new(t.db.clone(), settings).unwrap();
    let root = token("em-root");
    call(&s, "GET", "/v1/me", Some(&root), None).await;
    assert_eq!(
        call(&s, "POST", "/v1/platform/bootstrap", Some(&root), None)
            .await
            .0,
        StatusCode::OK
    );
    let (st, v) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&root),
        Some(json!({"name": "Brain Lab", "plan": "research", "owner_email": "Boss@Uni.Example"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    // Only platform staff may run a platform-flagged job; anyone else is refused.
    let (_, me) = call(&s, "GET", "/v1/me", Some(&root), None).await;
    let staff = rdl_core::UserId(me["user_id"].as_str().unwrap().parse().unwrap());
    assert!(t.worker.is_platform_actor(staff).await.unwrap());
    assert!(
        !t.worker
            .is_platform_actor(rdl_core::UserId(uuid::Uuid::new_v4()))
            .await
            .unwrap()
    );
    work(&s, &t).await;
    let got = inbox.lock().unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, ["boss@uni.example"]);
    assert!(
        got[0].1.contains("Subject: You are invited to Brain Lab"),
        "{}",
        got[0].1
    );
}
