//! CUSTOM BRANDING: how often the heartbeat goes out, set by the API (Douglas,
//! 17/12/2026, to spare its CPU). Contract fixed with the apiGDe tab:
//!
//! - the heartbeat reply may carry, at its root, "heartbeat": {"parado": 60,
//!   "ativo": 15, "sessao": 10, "ativo_por": 300}, in seconds. Values out of
//!   range go to the nearest limit, a missing one takes its default;
//! - "sessao" while a connection is open; "ativo" for "ativo_por" after the
//!   service started, the app was opened or the last connection ended; "parado"
//!   the rest of the time;
//! - a connection opened or closed, or the app opened, posts on the next tick;
//! - a window showing an open support request (fila.rs) counts as a connection:
//!   "sessao" pace, and its start and end post on the next tick;
//! - until the API sends the key: 15 s, 10 s with a connection, nothing else.
//!   A reply without the key keeps the last values, so an error reply cannot
//!   send every machine back to 15 s while the API is in trouble. Nothing is
//!   saved: a restart of the service starts over.
//!
//! Alerts and "atualizar" do not count as activity: the API repeats them in
//! every reply, which would hold every machine at "ativo".

use super::sync::TIME_TICK;
use hbb_common::{log, tokio::time::Instant};
use serde_json::Value;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const DEFAULT_IDLE: Duration = Duration::from_secs(15);
const DEFAULT_SESSION: Duration = Duration::from_secs(10);

/// The app's window was opened (it asks the service for the config then).
static APP_OPENED: AtomicBool = AtomicBool::new(false);

pub fn app_opened() {
    APP_OPENED.store(true, Ordering::SeqCst);
}

#[derive(Debug, Clone, PartialEq)]
struct Times {
    idle: Duration,
    active: Duration,
    session: Duration,
    active_for: Duration,
}

impl Times {
    fn parse(v: &Value) -> Option<Self> {
        let v = v.as_object()?;
        let secs = |key: &str, default: i64, min: i64, max: i64| {
            let n = v.get(key).and_then(Value::as_i64).unwrap_or(default);
            Duration::from_secs(n.clamp(min, max) as u64)
        };
        Some(Self {
            idle: secs("parado", 60, 15, 600),
            active: secs("ativo", 15, 10, 60),
            session: secs("sessao", 10, 10, 60),
            active_for: secs("ativo_por", 300, 0, 3600),
        })
    }
}

pub struct Pace {
    /// What the API set; None until it does.
    times: Option<Times>,
    last_sent: Option<Instant>,
    last_active: Instant,
    /// The connections in the last heartbeat sent.
    sent_conns: Vec<i32>,
    /// Whether the last heartbeat sent carried an open support request.
    sent_queued: bool,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            times: None,
            last_sent: None,
            last_active: Instant::now(),
            sent_conns: Vec::new(),
            sent_queued: false,
        }
    }
}

impl Pace {
    /// Called on every tick: whether a heartbeat goes out now. True counts as sent.
    /// `queued`: this heartbeat carries an open support request.
    pub fn due(&mut self, conns: &[i32], queued: bool) -> bool {
        let opened = APP_OPENED.swap(false, Ordering::SeqCst);
        self.due_at(Instant::now(), conns, opened, queued)
    }

    fn due_at(&mut self, now: Instant, conns: &[i32], opened: bool, queued: bool) -> bool {
        let busy = !conns.is_empty() || queued;
        if opened || busy || !self.sent_conns.is_empty() || self.sent_queued {
            self.last_active = now;
        }
        let every = match &self.times {
            None if !busy => DEFAULT_IDLE,
            None => DEFAULT_SESSION,
            Some(t) if busy => t.session,
            Some(t) if now.duration_since(self.last_active) < t.active_for => t.active,
            Some(t) => t.idle,
        };
        let changed = queued != self.sent_queued
            || (self.times.is_some() && (opened || conns != self.sent_conns.as_slice()));
        // Half a tick of slack, so a tick landing just short of the mark does not
        // push the post to the next one.
        let due = changed
            || self
                .last_sent
                .map(|x| now.duration_since(x) + TIME_TICK / 2 >= every)
                .unwrap_or(true);
        if due {
            self.last_sent = Some(now);
            self.sent_conns = conns.to_vec();
            self.sent_queued = queued;
        }
        due
    }

    /// The "heartbeat" of a reply.
    pub fn set(&mut self, v: &Value) {
        let Some(times) = Times::parse(v) else {
            return;
        };
        if self.times.as_ref() != Some(&times) {
            log::info!("heartbeat pace set by the server: {:?}", times);
            self.times = Some(times);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Ticks from `from` to `to` seconds, every 5 s; returns when it posted.
    fn run(p: &mut Pace, t0: Instant, from: u64, to: u64, conns: &[i32]) -> Vec<u64> {
        (from..=to)
            .step_by(5)
            .filter(|s| p.due_at(t0 + Duration::from_secs(*s), conns, false, false))
            .collect()
    }

    fn pace(t0: Instant) -> Pace {
        Pace {
            last_active: t0,
            ..Default::default()
        }
    }

    #[test]
    fn test_without_the_key_as_before() {
        let t0 = Instant::now();
        let mut p = pace(t0);
        assert_eq!(run(&mut p, t0, 0, 45, &[]), vec![0, 15, 30, 45]);
        assert_eq!(run(&mut p, t0, 50, 75, &[1]), vec![55, 65, 75]);
        // No extra post when the connection ends.
        assert_eq!(run(&mut p, t0, 80, 105, &[]), vec![90, 105]);
    }

    #[test]
    fn test_slows_down_when_idle() {
        let t0 = Instant::now();
        let mut p = pace(t0);
        p.set(&json!({"parado": 60, "ativo": 15, "sessao": 10, "ativo_por": 30}));
        assert_eq!(run(&mut p, t0, 0, 150, &[]), vec![0, 15, 75, 135]);
    }

    #[test]
    fn test_connection_and_app_opened_post_at_once() {
        let t0 = Instant::now();
        let mut p = pace(t0);
        p.set(&json!({"parado": 60, "ativo": 15, "sessao": 10, "ativo_por": 30}));
        run(&mut p, t0, 0, 135, &[]);
        assert_eq!(run(&mut p, t0, 140, 160, &[7]), vec![140, 150, 160]);
        // The end goes out at once, then "ativo" for 30 s.
        assert_eq!(run(&mut p, t0, 165, 255, &[]), vec![165, 180, 240]);
        assert!(p.due_at(t0 + Duration::from_secs(260), &[], true, false));
        assert_eq!(run(&mut p, t0, 265, 285, &[]), vec![275]);
    }

    #[test]
    fn test_support_request_goes_at_session_pace() {
        let t0 = Instant::now();
        let mut p = pace(t0);
        p.set(&json!({"parado": 60, "ativo": 15, "sessao": 10, "ativo_por": 30}));
        run(&mut p, t0, 0, 135, &[]);
        let queued = |p: &mut Pace, s: u64| p.due_at(t0 + Duration::from_secs(s), &[], false, true);
        // The request posts at once, then every 10 s.
        assert!(queued(&mut p, 140));
        assert!(!queued(&mut p, 145));
        assert!(queued(&mut p, 150));
        // Its end posts at once too.
        assert!(p.due_at(t0 + Duration::from_secs(155), &[], false, false));
    }

    #[test]
    fn test_limits_and_bad_values() {
        let t = Times::parse(&json!({"parado": 1, "ativo": 999, "sessao": "x", "ativo_por": -5}))
            .unwrap();
        assert_eq!(t.idle.as_secs(), 15);
        assert_eq!(t.active.as_secs(), 60);
        assert_eq!(t.session.as_secs(), 10);
        assert_eq!(t.active_for.as_secs(), 0);
        assert!(Times::parse(&json!(60)).is_none());
        assert!(Times::parse(&Value::Null).is_none());
    }
}
