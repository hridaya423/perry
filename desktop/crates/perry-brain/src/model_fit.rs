/// `Chip`: the Apple silicon generation and tier parsed from the CPU brand string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip {
    pub generation: i64,
    pub kind: ChipKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    Base,
    Pro,
    Max,
    Ultra,
}

impl Chip {
    pub fn new(generation: i64, kind: ChipKind) -> Self {
        Self { generation, kind }
    }

    pub fn from_brand_string(brand: &str) -> Self {
        let words: Vec<&str> = brand.split(' ').filter(|word| !word.is_empty()).collect();
        let Some(index) = words.iter().position(|word| word.starts_with('M') && word[1..].parse::<i64>().is_ok())
        else {
            return Self::new(0, ChipKind::Base);
        };
        let kind = match words.get(index + 1).copied() {
            Some("Pro") => ChipKind::Pro,
            Some("Max") => ChipKind::Max,
            Some("Ultra") => ChipKind::Ultra,
            _ => ChipKind::Base,
        };
        Self::new(words[index][1..].parse().unwrap_or(0), kind)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerSource {
    Ac,
    Battery,
}

/// `ProcessInfo.ThermalState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalState {
    Nominal,
    Fair,
    Serious,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachineProfile {
    pub memory_bytes: u64,
    pub working_set_bytes: u64,
    pub chip: Chip,
    pub gpu_cores: Option<i64>,
    pub power_source: PowerSource,
    pub low_power_mode: bool,
    pub thermal_state: ThermalState,
    pub apple_intelligence_available: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRung {
    pub name: String,
    pub quant: String,
    pub download_gb: f64,
    pub active_gb: f64,
    pub compact_active_gb: Option<f64>,
    pub repo: String,
    pub files: Vec<String>,
}

impl ModelRung {
    fn new(name: &str, quant: &str, download_gb: f64, active_gb: f64, compact_active_gb: Option<f64>) -> Self {
        Self {
            name: name.to_owned(),
            quant: quant.to_owned(),
            download_gb,
            active_gb,
            compact_active_gb,
            repo: format!("unsloth/{name}-GGUF"),
            files: vec![format!("{name}-{quant}.gguf"), "mmproj-F16.gguf".to_owned()],
        }
    }

    fn hosted(mut self, repo: &str, files: [&str; 2]) -> Self {
        self.repo = repo.to_owned();
        self.files = files.iter().map(|file| (*file).to_owned()).collect();
        self
    }

    pub fn id(&self) -> String {
        format!("{}-{}", self.name, self.quant)
    }

    pub fn warm_gb(&self) -> f64 {
        self.download_gb
    }

    pub fn holo31_4b_q4km() -> Self {
        Self::new("Holo-3.1-4B", "Q4_K_M", 3.74, 5.9, Some(4.6))
            .hosted("mradermacher/Holo-3.1-4B-GGUF", ["Holo-3.1-4B.Q4_K_M.gguf", "Holo-3.1-4B.mmproj-f16.gguf"])
    }
    pub fn gui_owl15_2b_q4km() -> Self {
        Self::new("GUI-Owl-1.5-2B", "Q4_K_M", 1.93, 3.0, None).hosted(
            "mradermacher/GUI-Owl-1.5-2B-Instruct-GGUF",
            ["GUI-Owl-1.5-2B-Instruct.Q4_K_M.gguf", "GUI-Owl-1.5-2B-Instruct.mmproj-f16.gguf"],
        )
    }
    pub fn qwen35_0_8b_q4km() -> Self {
        Self::new("Qwen3.5-0.8B", "Q4_K_M", 0.73, 0.73, None)
    }
    pub fn qwen35_2b_udq4kxl() -> Self {
        Self::new("Qwen3.5-2B", "UD-Q4_K_XL", 2.0, 3.0, None)
    }
    pub fn qwen35_4b_udq4kxl() -> Self {
        Self::new("Qwen3.5-4B", "UD-Q4_K_XL", 3.6, 5.9, Some(4.6))
    }
    pub fn qwen35_9b_udq4kxl() -> Self {
        Self::new("Qwen3.5-9B", "UD-Q4_K_XL", 6.9, 9.2, None)
    }
    pub fn qwen35_9b_udq6kxl() -> Self {
        Self::new("Qwen3.5-9B", "UD-Q6_K_XL", 9.7, 12.0, None)
    }
    pub fn qwen36_35b_udiq4xs() -> Self {
        Self::new("Qwen3.6-35B-A3B", "UD-IQ4_XS", 18.6, 20.8, None)
    }
    pub fn qwen36_35b_udq4kxl() -> Self {
        Self::new("Qwen3.6-35B-A3B", "UD-Q4_K_XL", 23.3, 25.4, None)
    }
    pub fn qwen36_35b_udq6k() -> Self {
        Self::new("Qwen3.6-35B-A3B", "UD-Q6_K", 30.2, 32.3, None)
    }
    pub fn qwen36_35b_q80() -> Self {
        Self::new("Qwen3.6-35B-A3B", "Q8_0", 37.8, 39.9, None)
    }
    pub fn qwen38_27b_udiq4xs() -> Self {
        Self::new("Qwen3.8-27B", "UD-IQ4_XS", 15.2, 18.1, None)
    }
    pub fn qwen38_27b_udq5kxl() -> Self {
        Self::new("Qwen3.8-27B", "UD-Q5_K_XL", 21.8, 24.7, None)
    }
    pub fn qwen38_27b_udq6k() -> Self {
        Self::new("Qwen3.8-27B", "UD-Q6_K", 22.9, 25.8, None)
    }
    pub fn qwen38_27b_q80() -> Self {
        Self::new("Qwen3.8-27B", "Q8_0", 30.0, 32.9, None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryBudget {
    Nothing,
    UpTo2Gb,
    KeepMainReady,
}

impl MemoryBudget {
    pub const ALL: [MemoryBudget; 3] = [Self::Nothing, Self::UpTo2Gb, Self::KeepMainReady];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lane {
    Interactive,
    Deep,
    Helper,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Helper {
    AppleFoundationModels,
    Model(ModelRung),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recommendation {
    pub interactive: ModelRung,
    pub deep: Option<ModelRung>,
    pub helper: Helper,
    pub resident: Vec<Lane>,
    pub idle_memory_gb: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferSize {
    Recommended,
    Small,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Blocker {
    Memory,
    Disk { needed_gb: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelOffer {
    pub size: OfferSize,
    pub rung: ModelRung,
    pub blocker: Option<Blocker>,
}

const TIERS: [i64; 7] = [8, 16, 24, 32, 48, 64, 96];

pub struct ModelFit;

impl ModelFit {
    pub const FIT_SHARE: f64 = 0.75;
    pub const DISK_HEADROOM_GB: f64 = 2.0;

    pub fn interactive_ladder() -> Vec<ModelRung> {
        vec![
            ModelRung::qwen35_2b_udq4kxl(),
            ModelRung::qwen35_4b_udq4kxl(),
            ModelRung::qwen35_9b_udq4kxl(),
            ModelRung::qwen35_9b_udq6kxl(),
            ModelRung::qwen36_35b_udiq4xs(),
            ModelRung::qwen36_35b_udq4kxl(),
            ModelRung::qwen36_35b_udq6k(),
            ModelRung::qwen36_35b_q80(),
        ]
    }

    pub fn deep_ladder() -> Vec<ModelRung> {
        vec![
            ModelRung::qwen38_27b_udiq4xs(),
            ModelRung::qwen38_27b_udq5kxl(),
            ModelRung::qwen38_27b_udq6k(),
            ModelRung::qwen38_27b_q80(),
        ]
    }

    pub fn lineup() -> Vec<ModelRung> {
        vec![ModelRung::holo31_4b_q4km(), ModelRung::gui_owl15_2b_q4km()]
    }

    pub fn offers(profile: &MachineProfile, free_disk_bytes: i64) -> Vec<ModelOffer> {
        [OfferSize::Recommended, OfferSize::Small]
            .into_iter()
            .zip(Self::lineup())
            .map(|(size, rung)| {
                let needed = rung.download_gb + Self::DISK_HEADROOM_GB;
                let blocker = if !Self::fits(&rung, profile) {
                    Some(Blocker::Memory)
                } else if needed * 1e9 > free_disk_bytes as f64 {
                    Some(Blocker::Disk { needed_gb: needed })
                } else {
                    None
                };
                ModelOffer { size, rung, blocker }
            })
            .collect()
    }

    pub fn recommended(offers: &[ModelOffer]) -> Option<ModelOffer> {
        offers.iter().find(|offer| offer.blocker.is_none()).cloned()
    }

    pub fn recommend(profile: &MachineProfile, budget: MemoryBudget) -> Recommendation {
        let tier = Self::memory_tier(profile.memory_bytes);
        let is_base = profile.chip.kind == ChipKind::Base;
        let mut start: usize = match tier {
            8 => 1,
            16 => {
                if profile.chip.generation >= 3 {
                    2
                } else {
                    1
                }
            }
            24 => 3,
            32 => 4,
            48 => 5,
            64 => 6,
            _ => 7,
        };
        if is_base && tier >= 24 {
            start -= 1;
        }
        let interactive_ladder = Self::interactive_ladder();
        let interactive =
            Self::step_down(&interactive_ladder, start, profile, tier).unwrap_or_else(|| interactive_ladder[0].clone());
        let deep = if tier >= 32 && !is_base {
            let index = TIERS.iter().position(|value| *value == tier).unwrap_or(0);
            Self::step_down(&Self::deep_ladder(), index - 3, profile, tier)
        } else {
            None
        };
        let helper = if profile.apple_intelligence_available {
            Helper::AppleFoundationModels
        } else {
            Helper::Model(ModelRung::qwen35_0_8b_q4km())
        };
        let helper_gb = match &helper {
            Helper::Model(model) => model.warm_gb(),
            Helper::AppleFoundationModels => 0.0,
        };
        let mut resident = Vec::new();
        let mut idle_memory_gb = 0.0;
        match budget {
            MemoryBudget::Nothing => {}
            MemoryBudget::UpTo2Gb => {
                resident = vec![Lane::Helper];
                idle_memory_gb = helper_gb;
            }
            MemoryBudget::KeepMainReady => {
                resident = vec![Lane::Interactive];
                idle_memory_gb = interactive.warm_gb();
                if let Some(deep) = &deep
                    && tier >= 96
                {
                    resident.push(Lane::Deep);
                    idle_memory_gb += deep.warm_gb();
                }
            }
        }
        Recommendation { interactive, deep, helper, resident, idle_memory_gb }
    }

    pub fn fits(model: &ModelRung, profile: &MachineProfile) -> bool {
        Self::fits_in_tier(model, profile, Self::memory_tier(profile.memory_bytes))
    }

    fn fits_in_tier(model: &ModelRung, profile: &MachineProfile, tier: i64) -> bool {
        let active = if tier == 8 { model.compact_active_gb.unwrap_or(model.active_gb) } else { model.active_gb };
        active * 1e9 <= Self::FIT_SHARE * profile.working_set_bytes as f64
    }

    fn step_down(ladder: &[ModelRung], start: usize, profile: &MachineProfile, tier: i64) -> Option<ModelRung> {
        ladder[..=start].iter().rev().find(|rung| Self::fits_in_tier(rung, profile, tier)).cloned()
    }

    fn memory_tier(bytes: u64) -> i64 {
        let gib = bytes as f64 / (1u64 << 30) as f64;
        TIERS.iter().rev().find(|tier| **tier as f64 <= gib + 0.5).copied().unwrap_or(TIERS[0])
    }
}
