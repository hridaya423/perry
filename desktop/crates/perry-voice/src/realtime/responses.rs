use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RealtimeVoicePacketTag {
    pub session_id: i64,
    pub utterance_generation: i64,
}

impl RealtimeVoicePacketTag {
    pub fn new(session_id: i64, utterance_generation: i64) -> Self {
        Self { session_id, utterance_generation }
    }

    pub fn is_older(self, other: Self) -> bool {
        self.session_id < other.session_id
            || (self.session_id == other.session_id && self.utterance_generation < other.utterance_generation)
    }

    pub fn is_newer(self, other: Self) -> bool {
        other.is_older(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeVoiceResponseRequest {
    pub tag: RealtimeVoicePacketTag,
    pub nonce: String,
}

impl RealtimeVoiceResponseRequest {
    pub const METADATA_KEY: &str = "perry_response_request_nonce";

    pub fn new(tag: RealtimeVoicePacketTag) -> Self {
        Self::with_nonce(tag, Uuid::new_v4().to_string().to_uppercase())
    }

    pub fn with_nonce(tag: RealtimeVoicePacketTag, nonce: impl Into<String>) -> Self {
        Self { tag, nonce: nonce.into() }
    }

    pub fn metadata(&self) -> BTreeMap<String, String> {
        BTreeMap::from([(Self::METADATA_KEY.to_owned(), self.nonce.clone())])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeVoiceOutputReservation {
    pub token: Uuid,
    pub tag: RealtimeVoicePacketTag,
    pub response_id: String,
    pub frame_count: usize,
}

#[derive(Debug, Default)]
pub struct RealtimeVoiceOutputReservationLedger {
    reservations: HashMap<Uuid, RealtimeVoiceOutputReservation>,
    reserved_frames: usize,
}

impl RealtimeVoiceOutputReservationLedger {
    pub const MAXIMUM_FRAMES: usize = 720_000;
    pub const MAXIMUM_BUFFERS: usize = 2_048;

    pub fn reserved_frames(&self) -> usize {
        self.reserved_frames
    }

    pub fn reserved_buffers(&self) -> usize {
        self.reservations.len()
    }

    pub fn all_reservations(&self) -> Vec<RealtimeVoiceOutputReservation> {
        self.reservations.values().cloned().collect()
    }

    pub fn reserve(
        &mut self,
        tag: RealtimeVoicePacketTag,
        response_id: &str,
        frame_count: usize,
    ) -> Option<RealtimeVoiceOutputReservation> {
        if response_id.is_empty()
            || frame_count == 0
            || frame_count > Self::MAXIMUM_FRAMES - self.reserved_frames
            || self.reservations.len() >= Self::MAXIMUM_BUFFERS
        {
            return None;
        }
        let reservation =
            RealtimeVoiceOutputReservation { token: Uuid::new_v4(), tag, response_id: response_id.into(), frame_count };
        self.reservations.insert(reservation.token, reservation.clone());
        self.reserved_frames += frame_count;
        Some(reservation)
    }

    pub fn complete(&mut self, reservation: &RealtimeVoiceOutputReservation) {
        if self.reservations.get(&reservation.token) != Some(reservation) {
            return;
        }
        self.reservations.remove(&reservation.token);
        self.reserved_frames -= reservation.frame_count;
    }

    pub fn invalidate(&mut self, tag: RealtimeVoicePacketTag, response_id: Option<&str>) {
        let matches: Vec<_> = self
            .reservations
            .values()
            .filter(|reservation| {
                reservation.tag == tag && response_id.is_none_or(|id| reservation.response_id == id)
            })
            .cloned()
            .collect();
        for reservation in &matches {
            self.complete(reservation);
        }
    }

    pub fn invalidate_all(&mut self) {
        let current: Vec<_> = self.reservations.values().cloned().collect();
        for reservation in &current {
            self.complete(reservation);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeVoiceTranscriptCorrelation {
    Matched(RealtimeVoicePacketTag),
    Uncorrelated(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeVoiceTransportEvent {
    SessionReady,
    SpeechStarted,
    SpeechStopped,
    TranscriptDelta(String, RealtimeVoiceTranscriptCorrelation),
    TranscriptFinal(String, RealtimeVoiceTranscriptCorrelation),
    AssistantTranscriptDelta(String, Option<String>),
    AssistantTranscriptFinal(String, Option<String>),
    ResponseStarted(Option<String>, Option<BTreeMap<String, String>>),
    ResponseFinished(Option<String>),
    ResponseInterrupted(Option<String>),
    Audio(Vec<u8>, Option<String>),
    Ignored,
    Error(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RealtimeVoiceTransportCorrelation {
    pending_commit_tags: VecDeque<RealtimeVoicePacketTag>,
    item_tags: HashMap<String, RealtimeVoicePacketTag>,
}

impl RealtimeVoiceTransportCorrelation {
    pub const LIMIT: usize = 128;

    pub fn pending_commit_count(&self) -> usize {
        self.pending_commit_tags.len()
    }

    pub fn correlated_item_count(&self) -> usize {
        self.item_tags.len()
    }

    pub fn is_at_capacity(&self) -> bool {
        self.item_tags.len() >= Self::LIMIT
    }

    pub fn enqueue_commit(&mut self, tag: RealtimeVoicePacketTag) -> bool {
        if self.pending_commit_tags.len() >= Self::LIMIT || self.item_tags.len() >= Self::LIMIT {
            return false;
        }
        self.pending_commit_tags.push_back(tag);
        true
    }

    pub fn remove_pending_commit(&mut self, tag: RealtimeVoicePacketTag) {
        if let Some(index) = self.pending_commit_tags.iter().position(|pending| *pending == tag) {
            self.pending_commit_tags.remove(index);
        }
    }

    pub fn acknowledge(&mut self, item_id: Option<&str>) -> Option<RealtimeVoicePacketTag> {
        let item_id = item_id.filter(|id| !id.is_empty())?;
        if let Some(existing) = self.item_tags.get(item_id) {
            return Some(*existing);
        }
        if self.item_tags.len() >= Self::LIMIT {
            return None;
        }
        let tag = self.pending_commit_tags.pop_front()?;
        self.item_tags.insert(item_id.to_owned(), tag);
        Some(tag)
    }

    pub fn transcript_correlation(&self, item_id: Option<&str>) -> RealtimeVoiceTranscriptCorrelation {
        match item_id.filter(|id| !id.is_empty()).and_then(|id| self.item_tags.get(id)) {
            Some(tag) => RealtimeVoiceTranscriptCorrelation::Matched(*tag),
            None => RealtimeVoiceTranscriptCorrelation::Uncorrelated(item_id.map(str::to_owned)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealtimeVoiceTranscriptSource {
    Realtime,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeVoiceTranscriptCommit {
    pub tag: RealtimeVoicePacketTag,
    pub text: String,
    pub source: RealtimeVoiceTranscriptSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    Accepted(RealtimeVoiceResponseRequest),
    MissingMetadata,
    ActiveResponse,
    DuplicateActive,
    Stale,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RealtimeVoiceResponseTracker {
    active_response_id: Option<String>,
    active_request: Option<RealtimeVoiceResponseRequest>,
    pending_request: Option<RealtimeVoiceResponseRequest>,
    ignored_response_ids: VecDeque<String>,
}

impl RealtimeVoiceResponseTracker {
    const IGNORED_RESPONSE_LIMIT: usize = 128;

    pub fn active_response_id(&self) -> Option<&str> {
        self.active_response_id.as_deref()
    }

    pub fn active_request(&self) -> Option<&RealtimeVoiceResponseRequest> {
        self.active_request.as_ref()
    }

    pub fn pending_request(&self) -> Option<&RealtimeVoiceResponseRequest> {
        self.pending_request.as_ref()
    }

    pub fn ignored_response_count(&self) -> usize {
        self.ignored_response_ids.len()
    }

    pub fn authorized_request_count(&self) -> usize {
        usize::from(self.pending_request.is_some() || self.active_request.is_some())
    }

    pub fn authorize(&mut self, request: &RealtimeVoiceResponseRequest) -> bool {
        if request.nonce.is_empty()
            || self.pending_request.is_some()
            || self.active_request.is_some()
            || self.active_response_id.is_some()
        {
            return false;
        }
        self.pending_request = Some(request.clone());
        true
    }

    pub fn admit(&mut self, response_id: Option<&str>, metadata: Option<&BTreeMap<String, String>>) -> Admission {
        let nonce_in = |metadata: Option<&BTreeMap<String, String>>| {
            metadata.and_then(|metadata| metadata.get(RealtimeVoiceResponseRequest::METADATA_KEY)).cloned()
        };
        let Some(response_id) = response_id.filter(|id| !id.is_empty()) else {
            return if self.pending_request.is_none() { Admission::Stale } else { Admission::MissingMetadata };
        };
        if let Some(active) = &self.active_response_id {
            if response_id == active
                && nonce_in(metadata) == self.active_request.as_ref().map(|request| request.nonce.clone())
            {
                return Admission::DuplicateActive;
            }
            if response_id == active {
                return Admission::ActiveResponse;
            }
            self.ignore(Some(response_id));
            return Admission::ActiveResponse;
        }
        if self.ignored_response_ids.iter().any(|id| id == response_id) {
            return Admission::Stale;
        }
        let Some(nonce) = nonce_in(metadata).filter(|nonce| !nonce.is_empty()) else {
            self.ignore(Some(response_id));
            return if self.pending_request.is_none() { Admission::Stale } else { Admission::MissingMetadata };
        };
        let Some(pending) = self.pending_request.take_if(|pending| pending.nonce == nonce) else {
            self.ignore(Some(response_id));
            return Admission::Stale;
        };
        self.active_response_id = Some(response_id.to_owned());
        self.active_request = Some(pending.clone());
        Admission::Accepted(pending)
    }

    pub fn cancel(&mut self) {
        let active = self.active_response_id.take();
        self.ignore(active.as_deref());
        self.active_request = None;
        self.pending_request = None;
    }

    pub fn cancel_tag(&mut self, tag: RealtimeVoicePacketTag) {
        if self.pending_request.as_ref().is_some_and(|pending| pending.tag == tag) {
            self.pending_request = None;
        }
        if self.active_request.as_ref().is_none_or(|active| active.tag != tag) {
            return;
        }
        self.drop_active();
    }

    pub fn cancel_request(&mut self, request: &RealtimeVoiceResponseRequest) {
        if self.pending_request.as_ref() == Some(request) {
            self.pending_request = None;
        }
        if self.active_request.as_ref() != Some(request) {
            return;
        }
        self.drop_active();
    }

    pub fn accepts(&self, response_id: Option<&str>) -> bool {
        let (Some(response_id), Some(active)) =
            (response_id.filter(|id| !id.is_empty()), self.active_response_id.as_deref())
        else {
            return false;
        };
        if self.ignored_response_ids.iter().any(|id| id == response_id) {
            return false;
        }
        active == response_id
    }

    pub fn accepts_for_tag(&self, response_id: Option<&str>, tag: RealtimeVoicePacketTag) -> bool {
        self.active_request.as_ref().is_some_and(|active| active.tag == tag) && self.accepts(response_id)
    }

    pub fn finish(&mut self, response_id: Option<&str>) -> bool {
        if !self.accepts(response_id) {
            return false;
        }
        self.drop_active();
        true
    }

    pub fn interrupt(&mut self, response_id: Option<&str>) -> bool {
        self.finish(response_id)
    }

    pub fn reset(&mut self) {
        self.active_response_id = None;
        self.active_request = None;
        self.pending_request = None;
        self.ignored_response_ids.clear();
    }

    fn drop_active(&mut self) {
        let active = self.active_response_id.take();
        self.ignore(active.as_deref());
        self.active_request = None;
    }

    fn ignore(&mut self, response_id: Option<&str>) {
        let Some(response_id) = response_id else { return };
        if self.ignored_response_ids.iter().any(|id| id == response_id) {
            return;
        }
        self.ignored_response_ids.push_back(response_id.to_owned());
        while self.ignored_response_ids.len() > Self::IGNORED_RESPONSE_LIMIT {
            self.ignored_response_ids.pop_front();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptResult {
    Pending,
    Committed(RealtimeVoiceTranscriptCommit),
    Duplicate,
    Stale,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchResult {
    Dispatched,
    Duplicate,
    Stale,
}

#[derive(Debug, Default)]
pub struct RealtimeVoiceCommitBarrier {
    active_tag: Option<RealtimeVoicePacketTag>,
    input_commit_complete: HashSet<RealtimeVoicePacketTag>,
    committed_transcript: HashSet<RealtimeVoicePacketTag>,
    dispatched_transcript: HashSet<RealtimeVoicePacketTag>,
    failed_input: HashSet<RealtimeVoicePacketTag>,
    pending_transcripts: HashMap<RealtimeVoicePacketTag, RealtimeVoiceTranscriptCommit>,
}

impl RealtimeVoiceCommitBarrier {
    pub fn active_tag(&self) -> Option<RealtimeVoicePacketTag> {
        self.active_tag
    }

    pub fn advance(&mut self, tag: RealtimeVoicePacketTag) {
        if self.active_tag.is_some_and(|active| !tag.is_newer(active)) {
            return;
        }
        self.active_tag = Some(tag);
        self.input_commit_complete.retain(|kept| *kept == tag);
        self.committed_transcript.retain(|kept| *kept == tag);
        self.dispatched_transcript.retain(|kept| *kept == tag);
        self.failed_input.retain(|kept| *kept == tag);
        self.pending_transcripts.retain(|kept, _| *kept == tag);
    }

    pub fn mark_input_committed(&mut self, tag: RealtimeVoicePacketTag) -> Option<RealtimeVoiceTranscriptCommit> {
        if Some(tag) != self.active_tag || self.failed_input.contains(&tag) {
            return None;
        }
        self.input_commit_complete.insert(tag);
        let pending = self.pending_transcripts.remove(&tag)?;
        self.commit(pending)
    }

    pub fn fail_input(&mut self, tag: RealtimeVoicePacketTag) {
        if Some(tag) != self.active_tag {
            return;
        }
        self.failed_input.insert(tag);
        self.pending_transcripts.remove(&tag);
    }

    pub fn offer_transcript(
        &mut self,
        text: &str,
        source: RealtimeVoiceTranscriptSource,
        tag: RealtimeVoicePacketTag,
    ) -> TranscriptResult {
        if Some(tag) != self.active_tag {
            return TranscriptResult::Stale;
        }
        if self.failed_input.contains(&tag) {
            return TranscriptResult::Failed;
        }
        if self.committed_transcript.contains(&tag) {
            return TranscriptResult::Duplicate;
        }
        let text = text.trim();
        // An empty provider final settles the item under the same commit barrier as speech.
        if text.is_empty() && source == RealtimeVoiceTranscriptSource::Fallback {
            return TranscriptResult::Stale;
        }
        let candidate = RealtimeVoiceTranscriptCommit { tag, text: text.into(), source };
        if source == RealtimeVoiceTranscriptSource::Realtime && !self.input_commit_complete.contains(&tag) {
            self.pending_transcripts.entry(tag).or_insert(candidate);
            return TranscriptResult::Pending;
        }
        match self.commit(candidate) {
            Some(committed) => TranscriptResult::Committed(committed),
            None => TranscriptResult::Duplicate,
        }
    }

    pub fn dispatch(&mut self, commit: &RealtimeVoiceTranscriptCommit) -> DispatchResult {
        if Some(commit.tag) != self.active_tag || !self.committed_transcript.contains(&commit.tag) {
            return DispatchResult::Stale;
        }
        if !self.dispatched_transcript.insert(commit.tag) {
            return DispatchResult::Duplicate;
        }
        DispatchResult::Dispatched
    }

    fn commit(&mut self, candidate: RealtimeVoiceTranscriptCommit) -> Option<RealtimeVoiceTranscriptCommit> {
        self.committed_transcript.insert(candidate.tag).then_some(candidate)
    }
}
