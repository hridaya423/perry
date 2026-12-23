//! `AppController+InterviewMemory`: saves what the interview learned and reads the memory another
//! assistant keeps.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::prompt::memory_extraction::LearnedFact;
use perry_brain::talk::pronunciation::{Pronunciation, PronunciationSource, PronunciationStore};
use perry_contract::state::onboarding::MemoryService;
use perry_guide::memory_store::{Category, MemoryRecord, MemoryStore};
use perry_platform::url_opener::UrlOpener;
use uuid::Uuid;

use crate::agent::coordinator::{AgentCoordinator, RunKind};
use crate::onboarding::interview::Facts;

pub const SIGNED_OUT: &str = "SIGNED_OUT";

pub struct InterviewMemoryServices {
    pub memory_files: Option<Arc<MemoryFiles>>,
    pub pronunciations: Rc<PronunciationStore>,
    pub memory: Arc<MemoryStore>,
    pub set_memory_enabled: Rc<dyn Fn(bool) -> LocalBoxFuture<'static, ()>>,
    pub urls: Arc<dyn UrlOpener>,
    pub agent: AgentCoordinator,
    pub speak: Rc<dyn Fn(&str)>,
    pub browser_name: Option<String>,
}

pub fn service_name(service: MemoryService) -> &'static str {
    match service {
        MemoryService::ChatGpt => "ChatGPT",
        MemoryService::Claude => "Claude",
    }
}

pub fn memory_page(service: MemoryService) -> &'static str {
    match service {
        MemoryService::ChatGpt => "https://chatgpt.com/#settings/Personalization",
        MemoryService::Claude => "https://claude.ai/settings/capabilities",
    }
}

pub fn import_goal(service: MemoryService, browser_name: &str) -> String {
    match service {
        MemoryService::ChatGpt => format!(
            "ChatGPT’s settings are open in {browser_name}, on Personalization. Open the memory summary, or Manage memories. It opens in a dialog over the settings. ChatGPT can take up to a minute to write the summary, so look again every few seconds until the text appears. Read the text inside the dialog, not the page behind it, and scroll inside the dialog to its end if it is long. Give all of it back word for word as your answer, with nothing added. Do not change or delete anything. If the page asks me to sign in or log in, answer exactly {SIGNED_OUT}."
        ),
        MemoryService::Claude => format!(
            "Claude’s settings are open in {browser_name}, on Capabilities. Find Memory and open what Claude remembers about me. It may open in a dialog: read the text inside the dialog, not the page behind it, and scroll inside it to the end. Wait until it has loaded, then give all of it back word for word as your answer, with nothing added. Do not change or delete anything. If the page asks me to sign in or log in, answer exactly {SIGNED_OUT}."
        ),
    }
}

pub async fn save_interview(services: &InterviewMemoryServices, facts: &Facts) {
    let Some(files) = &services.memory_files else { return };
    for (field, value) in [
        ("Name", &facts.name),
        ("Work", &facts.work),
        ("Apps", &facts.apps),
        ("Learning goal", &facts.goal),
        ("Answer style", &facts.style),
    ] {
        let _ = files.set_profile_field(field, value);
    }
    if !facts.name.is_empty() && !facts.spoken.is_empty() {
        let _ = services.pronunciations.set(Pronunciation::new(&facts.name, &facts.spoken, PronunciationSource::User));
    }
    (services.set_memory_enabled)(true).await;
}

/// Opens the other assistant's memory page and asks an agent run to read it, three tries at most.
/// Cancel by dropping the future.
pub async fn import_memory(services: &InterviewMemoryServices, service: MemoryService) -> Option<String> {
    let page = memory_page(service);
    let browser_name = services.browser_name.as_deref().unwrap_or("the browser");
    let goal = import_goal(service, browser_name);
    for attempt in 0..3 {
        if attempt > 0 {
            (services.speak)(&format!("Sign in to {}, and I’ll try again.", service_name(service)));
            tokio::time::sleep(Duration::from_secs(20)).await;
        }
        let _ = services.urls.open(page);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let answer = services
            .agent
            .run(Uuid::new_v4(), &goal, RunKind::DoTask, Uuid::new_v4(), None, None)
            .to_end(|_| {})
            .await
            .answer;
        let reply = answer.trim();
        if reply.contains(SIGNED_OUT) {
            continue;
        }
        return (!reply.is_empty()).then(|| reply.to_owned());
    }
    None
}

pub async fn save_imported_facts(services: &InterviewMemoryServices, facts: &[LearnedFact]) {
    if facts.is_empty() {
        return;
    }
    (services.set_memory_enabled)(true).await;
    for fact in facts {
        services
            .memory
            .remember(MemoryRecord::new(Category::AboutYou, fact.text.clone()).with_subject(fact.subject.clone()));
    }
}
