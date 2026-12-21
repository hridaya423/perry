use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupPriority {
    Recommended,
    Quality,
    Privacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VoiceService {
    ElevenLabs,
    OpenAi,
    Cartesia,
}

impl VoiceService {
    pub const ALL: [VoiceService; 3] = [Self::ElevenLabs, Self::OpenAi, Self::Cartesia];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::ElevenLabs => "elevenLabs",
            Self::OpenAi => "openAI",
            Self::Cartesia => "cartesia",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupFacts {
    pub memory_gb: i64,
    pub mac_os_major: i64,
    pub speech_analyzer_supports_locale: bool,
    pub premium_system_voice: Option<String>,
    pub kokoro_installed: bool,
    pub voice_keys: HashSet<VoiceService>,
    pub cloud_brain_ready: bool,
    pub local_brain_capable: bool,
    pub local_model_fits: bool,
    pub priority: SetupPriority,
}

impl SetupFacts {
    /// Swift's defaults for every field but memory and OS version.
    pub fn new(memory_gb: i64, mac_os_major: i64) -> Self {
        Self {
            memory_gb,
            mac_os_major,
            speech_analyzer_supports_locale: true,
            premium_system_voice: None,
            kokoro_installed: false,
            voice_keys: HashSet::new(),
            cloud_brain_ready: false,
            local_brain_capable: false,
            local_model_fits: false,
            priority: SetupPriority::Recommended,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupBrain {
    Cloud,
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupVoice {
    Cloud(VoiceService),
    System(String),
    Kokoro,
    InstallKokoro,
    GuidedPremium,
    GetKey(VoiceService),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hearing {
    SpeechAnalyzer,
    OnDevice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupRecommendation {
    pub brain: SetupBrain,
    pub voice: SetupVoice,
    pub hearing: Hearing,
    pub hides_personal_details: bool,
    pub brain_note: Option<String>,
}

pub struct SetupAdvisor;

impl SetupAdvisor {
    pub const KOKORO_MINIMUM_MEMORY_GB: i64 = 16;

    pub fn recommend(facts: &SetupFacts) -> SetupRecommendation {
        let brain = Self::brain(facts);
        let private_cloud = brain == SetupBrain::Cloud && facts.priority == SetupPriority::Privacy;
        SetupRecommendation {
            brain,
            voice: Self::voice(facts),
            hearing: if facts.mac_os_major >= 26 && facts.speech_analyzer_supports_locale { Hearing::SpeechAnalyzer } else { Hearing::OnDevice },
            hides_personal_details: brain == SetupBrain::Cloud && facts.priority != SetupPriority::Quality,
            brain_note: private_cloud.then(|| {
                format!(
                    "This {} doesn’t have room for a private brain, so the brain stays in the cloud with personal details hidden.",
                    perry_core::machine::COMPUTER
                )
            }),
        }
    }

    fn brain(facts: &SetupFacts) -> SetupBrain {
        if facts.priority == SetupPriority::Privacy && facts.local_model_fits {
            return SetupBrain::Local;
        }
        if !facts.local_brain_capable {
            return SetupBrain::Cloud;
        }
        if facts.priority == SetupPriority::Privacy || !facts.cloud_brain_ready {
            SetupBrain::Local
        } else {
            SetupBrain::Cloud
        }
    }

    fn voice(facts: &SetupFacts) -> SetupVoice {
        if facts.priority != SetupPriority::Privacy
            && let Some(service) = VoiceService::ALL.iter().find(|service| facts.voice_keys.contains(service))
        {
            return SetupVoice::Cloud(*service);
        }
        if facts.priority == SetupPriority::Quality {
            return SetupVoice::GetKey(VoiceService::ElevenLabs);
        }
        if facts.kokoro_installed {
            return SetupVoice::Kokoro;
        }
        if let Some(premium) = &facts.premium_system_voice {
            return SetupVoice::System(premium.clone());
        }
        if facts.memory_gb >= Self::KOKORO_MINIMUM_MEMORY_GB {
            SetupVoice::InstallKokoro
        } else {
            SetupVoice::GuidedPremium
        }
    }
}
