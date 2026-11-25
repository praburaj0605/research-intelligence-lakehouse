//! Subject → user id cache (KI-008). Avoids a database write on every
//! request: the user row is upserted only on a miss, after the TTL, or when
//! the token's email/name changed. Bounded; cleared wholesale when full.

use rdl_core::UserId;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(300);
const MAX_ENTRIES: usize = 50_000;

struct Entry {
    user: UserId,
    email: Option<String>,
    name: Option<String>,
    at: Instant,
}

#[derive(Default)]
pub struct UserCache {
    map: Mutex<HashMap<String, Entry>>,
    misses: AtomicU64,
}

impl UserCache {
    pub fn get(&self, sub: &str, email: Option<&str>, name: Option<&str>) -> Option<UserId> {
        let map = self.map.lock().ok()?;
        let e = map.get(sub)?;
        (e.at.elapsed() < TTL && e.email.as_deref() == email && e.name.as_deref() == name)
            .then_some(e.user)
    }

    pub fn put(&self, sub: &str, email: Option<&str>, name: Option<&str>, user: UserId) {
        self.misses.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut map) = self.map.lock() {
            if map.len() >= MAX_ENTRIES {
                map.clear();
            }
            map.insert(
                sub.to_string(),
                Entry {
                    user,
                    email: email.map(str::to_string),
                    name: name.map(str::to_string),
                    at: Instant::now(),
                },
            );
        }
    }

    /// Number of database upserts performed (for tests and metrics).
    pub fn misses(&self) -> u64 {
        self.misses.load(Ordering::Relaxed)
    }
}
