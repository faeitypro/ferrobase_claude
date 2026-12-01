//! État partagé en mémoire : activité (sessions, IP, requêtes), blocages d'IP, mesures système.

use crate::auth;
use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::Notify;

/// Une IPv4 reçue sur une socket IPv6 (::ffff:1.2.3.4) est ramenée à 1.2.3.4,
/// pour que les blocages d'IP et les statistiques fonctionnent avec HOST=::.
pub fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

#[derive(Clone, Debug)]
pub struct RequestEntry {
    pub ts: i64,
    pub ip: String,
    pub user: Option<String>,
    pub role: Option<String>,
    /// "token", "key" ou "none"
    pub auth: &'static str,
    /// Ex. "mutation login" ou "query me, posts" (jamais les arguments : pas de mots de passe).
    pub op: String,
    pub ok: bool,
    pub error: Option<String>,
    pub duration_ms: u64,
}

#[derive(Default, Clone)]
pub struct IpStat {
    pub count: u64,
    pub last_seen: i64,
    pub last_user: Option<String>,
}

#[derive(Default, Clone)]
pub struct SessStat {
    pub ip: String,
    pub last_seen: i64,
    pub count: u64,
}

#[derive(Default)]
pub struct Activity {
    pub by_ip: HashMap<String, IpStat>,
    pub by_token: HashMap<String, SessStat>,
}

#[derive(Clone, Debug)]
pub struct Ban {
    pub reason: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

#[derive(Default, Clone)]
pub struct Metrics {
    pub proc_mem: u64,
    pub proc_cpu: f32,
    pub sys_total_mem: u64,
    pub sys_used_mem: u64,
    pub sys_cpu: f32,
    pub cpu_count: usize,
}

pub struct Runtime {
    pub started: Instant,
    pub started_unix: i64,
    pub requests_total: AtomicU64,
    pub errors_total: AtomicU64,
    pub log: Mutex<VecDeque<RequestEntry>>,
    log_cap: usize,
    pub activity: Mutex<Activity>,
    bans: RwLock<HashMap<String, Ban>>,
    pub metrics: RwLock<Metrics>,
    /// Déclenche l'arrêt propre de l'API (signal, panel).
    pub shutdown: Notify,
}

impl Runtime {
    pub fn new(log_cap: usize) -> Self {
        Self {
            started: Instant::now(),
            started_unix: auth::now(),
            requests_total: AtomicU64::new(0),
            errors_total: AtomicU64::new(0),
            log: Mutex::new(VecDeque::new()),
            log_cap: log_cap.max(1),
            activity: Mutex::new(Activity::default()),
            bans: RwLock::new(HashMap::new()),
            metrics: RwLock::new(Metrics::default()),
            shutdown: Notify::new(),
        }
    }

    pub fn record(&self, e: RequestEntry, session_id: Option<String>) {
        self.requests_total.fetch_add(1, Ordering::Relaxed);
        if !e.ok {
            self.errors_total.fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut a = self.activity.lock().unwrap();
            let cut = e.ts - 3600;
            if a.by_ip.len() > 5000 {
                a.by_ip.retain(|_, v| v.last_seen > cut);
            }
            if a.by_token.len() > 5000 {
                a.by_token.retain(|_, v| v.last_seen > cut);
            }
            let s = a.by_ip.entry(e.ip.clone()).or_default();
            s.count += 1;
            s.last_seen = e.ts;
            if let Some(u) = &e.user {
                s.last_user = Some(u.clone());
            }
            if let Some(id) = session_id {
                let t = a.by_token.entry(id).or_default();
                t.ip = e.ip.clone();
                t.last_seen = e.ts;
                t.count += 1;
            }
        }
        let mut log = self.log.lock().unwrap();
        if log.len() >= self.log_cap {
            log.pop_front();
        }
        log.push_back(e);
    }

    pub fn set_ban(&self, ip: String, ban: Ban) {
        self.bans.write().unwrap().insert(ip, ban);
    }

    pub fn remove_ban(&self, ip: &str) {
        self.bans.write().unwrap().remove(ip);
    }

    pub fn is_banned(&self, ip: &str) -> bool {
        match self.bans.read().unwrap().get(ip) {
            Some(b) => b.expires_at.map_or(true, |e| e > auth::now()),
            None => false,
        }
    }

    pub fn bans_snapshot(&self) -> Vec<(String, Ban)> {
        let now = auth::now();
        let mut v: Vec<_> = self
            .bans
            .read()
            .unwrap()
            .iter()
            .filter(|(_, b)| b.expires_at.map_or(true, |e| e > now))
            .map(|(k, b)| (k.clone(), b.clone()))
            .collect();
        v.sort_by(|a, b| b.1.created_at.cmp(&a.1.created_at));
        v
    }

    pub fn purge_expired_bans(&self) {
        let now = auth::now();
        self.bans.write().unwrap().retain(|_, b| b.expires_at.map_or(true, |e| e > now));
    }
}

/// Limite de requêtes par IP et par minute (fenêtre fixe). 0 = désactivé.
/// La table est vidée à chaque minute et plafonnée : mémoire bornée même sous attaque.
pub struct RateLimiter {
    limit: u32,
    state: Mutex<(i64, HashMap<String, u32>)>,
}

impl RateLimiter {
    const MAX_TRACKED: usize = 100_000;

    pub fn new(limit: u32) -> Self {
        Self { limit, state: Mutex::new((0, HashMap::new())) }
    }

    pub fn allow(&self, ip: &str) -> bool {
        if self.limit == 0 {
            return true;
        }
        let minute = auth::now() / 60;
        let mut st = self.state.lock().unwrap();
        if st.0 != minute {
            st.0 = minute;
            st.1.clear();
        }
        if st.1.len() >= Self::MAX_TRACKED && !st.1.contains_key(ip) {
            return true; // table pleine : on ne bloque pas les nouveaux venus (mémoire protégée)
        }
        let count = st.1.entry(ip.to_string()).or_insert(0);
        *count += 1;
        *count <= self.limit
    }
}

/// Mesure la RAM et le CPU (processus et machine) toutes les 2 secondes.
pub fn spawn_sampler(rt: Arc<Runtime>) {
    tokio::spawn(async move {
        let mut sys = System::new();
        let pid = sysinfo::get_current_pid().ok();
        loop {
            sys.refresh_memory();
            sys.refresh_cpu_usage();
            if let Some(pid) = pid {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&[pid]),
                    true,
                    ProcessRefreshKind::nothing().with_memory().with_cpu(),
                );
            }
            let cpus = sys.cpus().len().max(1);
            let (pm, pc) = pid
                .and_then(|p| sys.process(p))
                .map(|p| (p.memory(), p.cpu_usage() / cpus as f32))
                .unwrap_or((0, 0.0));
            *rt.metrics.write().unwrap() = Metrics {
                proc_mem: pm,
                proc_cpu: pc,
                sys_total_mem: sys.total_memory(),
                sys_used_mem: sys.used_memory(),
                sys_cpu: sys.global_cpu_usage(),
                cpu_count: cpus,
            };
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ts: i64, ip: &str, ok: bool) -> RequestEntry {
        RequestEntry {
            ts,
            ip: ip.into(),
            user: Some("bob".into()),
            role: Some("user".into()),
            auth: "token",
            op: "query me".into(),
            ok,
            error: None,
            duration_ms: 1,
        }
    }

    #[test]
    fn request_log_is_capped_and_keeps_newest() {
        let rt = Runtime::new(3);
        for i in 0..5 {
            rt.record(entry(i, "1.1.1.1", true), None);
        }
        let log = rt.log.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert_eq!(log.front().unwrap().ts, 2);
        assert_eq!(log.back().unwrap().ts, 4);
    }

    #[test]
    fn counters_and_activity_are_tracked() {
        let rt = Runtime::new(10);
        rt.record(entry(10, "1.1.1.1", true), Some("sess1".into()));
        rt.record(entry(11, "1.1.1.1", false), Some("sess1".into()));
        rt.record(entry(12, "2.2.2.2", true), None);
        assert_eq!(rt.requests_total.load(Ordering::Relaxed), 3);
        assert_eq!(rt.errors_total.load(Ordering::Relaxed), 1);
        let a = rt.activity.lock().unwrap();
        assert_eq!(a.by_ip["1.1.1.1"].count, 2);
        assert_eq!(a.by_token["sess1"].count, 2);
        assert_eq!(a.by_token["sess1"].ip, "1.1.1.1");
        assert!(!a.by_token.contains_key("2.2.2.2"));
    }

    #[test]
    fn bans_respect_expiry_and_removal() {
        let rt = Runtime::new(10);
        let now = auth::now();
        rt.set_ban("1.1.1.1".into(), Ban { reason: "x".into(), created_at: now, expires_at: None });
        rt.set_ban("2.2.2.2".into(), Ban { reason: "x".into(), created_at: now, expires_at: Some(now - 5) });
        rt.set_ban("3.3.3.3".into(), Ban { reason: "x".into(), created_at: now, expires_at: Some(now + 600) });
        assert!(rt.is_banned("1.1.1.1"));
        assert!(!rt.is_banned("2.2.2.2"), "un blocage expiré ne doit plus compter");
        assert!(rt.is_banned("3.3.3.3"));
        assert!(!rt.is_banned("9.9.9.9"));
        assert_eq!(rt.bans_snapshot().len(), 2);
        rt.remove_ban("1.1.1.1");
        assert!(!rt.is_banned("1.1.1.1"));
        rt.purge_expired_bans();
        assert_eq!(rt.bans_snapshot().len(), 1);
    }

    #[test]
    fn ipv4_mapped_addresses_are_normalized() {
        let mapped: IpAddr = "::ffff:1.2.3.4".parse().unwrap();
        assert_eq!(normalize_ip(mapped).to_string(), "1.2.3.4");
        let v6: IpAddr = "2001:db8::1".parse().unwrap();
        assert_eq!(normalize_ip(v6), v6);
        let v4: IpAddr = "10.0.0.1".parse().unwrap();
        assert_eq!(normalize_ip(v4), v4);
    }
}
