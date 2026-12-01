//! Statut du serveur exposé via PUT /server et GET /server-status.
//!
//! Valeurs acceptées : "running" | "restarting" | "stopping" | "maintenance"
//! Si aucune mise à jour pendant 10 secondes → passe automatiquement à "stopped".
//! "stopping" envoyé → passe immédiatement à "stopped" après l'acquittement.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const VALID_STATUSES: &[&str] = &["running", "restarting", "stopping", "maintenance"];
const AUTO_STOP_SECS: u64 = 10;

struct Inner {
    status: String,
    last_updated: Instant,
}

pub struct ServerStatus {
    inner: Mutex<Inner>,
}

impl ServerStatus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                status: "stopped".into(),
                last_updated: Instant::now(),
            }),
        })
    }

    /// Met à jour le statut. Retourne `true` si la valeur a changé.
    /// Si le statut reçu est "stopping", repasse immédiatement à "stopped".
    pub fn set(&self, new_status: &str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let changed = inner.status != new_status;
        if new_status == "stopping" {
            inner.status = "stopped".into();
        } else {
            inner.status = new_status.into();
        }
        inner.last_updated = Instant::now();
        changed
    }

    pub fn get(&self) -> String {
        self.inner.lock().unwrap().status.clone()
    }

    /// Appelé périodiquement : si aucune mise à jour depuis AUTO_STOP_SECS → "stopped".
    pub fn tick(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.status != "stopped"
            && inner.last_updated.elapsed() > Duration::from_secs(AUTO_STOP_SECS)
        {
            tracing::info!("server_status: aucune mise à jour depuis {}s → stopped", AUTO_STOP_SECS);
            inner.status = "stopped".into();
        }
    }
}

/// Lance la tâche de fond qui appelle `tick()` toutes les secondes.
pub fn spawn_watchdog(status: Arc<ServerStatus>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            status.tick();
        }
    });
}
