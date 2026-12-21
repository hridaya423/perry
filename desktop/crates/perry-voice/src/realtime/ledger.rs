use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RealtimeWorkerRole {
    Connection,
    Receiver,
    Commit,
    AudioIngress,
    Shutdown,
    Pipeline,
    CancellationCleanup,
    RouteRecovery,
}

impl RealtimeWorkerRole {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Connection => "connection",
            Self::Receiver => "receiver",
            Self::Commit => "commit",
            Self::AudioIngress => "audio_ingress",
            Self::Shutdown => "shutdown",
            Self::Pipeline => "pipeline",
            Self::CancellationCleanup => "cancellation_cleanup",
            Self::RouteRecovery => "route_recovery",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RealtimeWorkerToken {
    pub id: Uuid,
    pub role: RealtimeWorkerRole,
    pub session_generation: i64,
    pub utterance_generation: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealtimeTaskSnapshot {
    pub sequence: i64,
    pub session_generation: i64,
    pub utterance_generation: i64,
    pub active: i64,
    pub started: i64,
    pub finished: i64,
    pub active_by_role: BTreeMap<String, i64>,
    pub started_by_role: BTreeMap<String, i64>,
    pub finished_by_role: BTreeMap<String, i64>,
}

#[derive(Debug, Default)]
pub struct RealtimeTaskLedger {
    active_workers: HashMap<Uuid, RealtimeWorkerRole>,
    started_by_role: BTreeMap<RealtimeWorkerRole, i64>,
    finished_by_role: BTreeMap<RealtimeWorkerRole, i64>,
    sequence: i64,
}

impl RealtimeTaskLedger {
    pub fn start(
        &mut self,
        role: RealtimeWorkerRole,
        session_generation: i64,
        utterance_generation: i64,
    ) -> (RealtimeWorkerToken, RealtimeTaskSnapshot) {
        let token = RealtimeWorkerToken { id: Uuid::new_v4(), role, session_generation, utterance_generation };
        self.active_workers.insert(token.id, role);
        *self.started_by_role.entry(role).or_default() += 1;
        (token, self.snapshot(session_generation, utterance_generation))
    }

    pub fn finish(&mut self, token: RealtimeWorkerToken) -> Option<RealtimeTaskSnapshot> {
        if self.active_workers.get(&token.id) != Some(&token.role) {
            return None;
        }
        self.active_workers.remove(&token.id);
        *self.finished_by_role.entry(token.role).or_default() += 1;
        Some(self.snapshot(token.session_generation, token.utterance_generation))
    }

    fn snapshot(&mut self, session_generation: i64, utterance_generation: i64) -> RealtimeTaskSnapshot {
        self.sequence += 1;
        let mut active_by_role = BTreeMap::new();
        for role in self.active_workers.values() {
            *active_by_role.entry(role.raw_value().to_owned()).or_default() += 1;
        }
        RealtimeTaskSnapshot {
            sequence: self.sequence,
            session_generation,
            utterance_generation,
            active: self.active_workers.len() as i64,
            started: self.started_by_role.values().sum(),
            finished: self.finished_by_role.values().sum(),
            active_by_role,
            started_by_role: string_keys(&self.started_by_role),
            finished_by_role: string_keys(&self.finished_by_role),
        }
    }
}

fn string_keys(counts: &BTreeMap<RealtimeWorkerRole, i64>) -> BTreeMap<String, i64> {
    counts.iter().map(|(role, count)| (role.raw_value().to_owned(), *count)).collect()
}
