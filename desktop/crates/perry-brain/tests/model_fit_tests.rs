use perry_brain::model_fit::{
    Blocker, Chip, ChipKind, Helper, Lane, MachineProfile, MemoryBudget, ModelFit, ModelOffer, ModelRung, OfferSize,
    PowerSource, Recommendation, ThermalState,
};

const GIB: u64 = 1 << 30;

fn profile(chip: &str, gb: u64, working_set_share: f64, apple_intelligence: bool) -> MachineProfile {
    let memory = gb * GIB;
    MachineProfile {
        memory_bytes: memory,
        working_set_bytes: (memory as f64 * working_set_share) as u64,
        chip: Chip::from_brand_string(&format!("Apple {chip}")),
        gpu_cores: None,
        power_source: PowerSource::Ac,
        low_power_mode: false,
        thermal_state: ThermalState::Nominal,
        apple_intelligence_available: apple_intelligence,
    }
}

fn recommend_with(
    chip: &str,
    gb: u64,
    working_set_share: f64,
    budget: MemoryBudget,
    apple_intelligence: bool,
) -> Recommendation {
    ModelFit::recommend(&profile(chip, gb, working_set_share, apple_intelligence), budget)
}

fn recommend(chip: &str, gb: u64) -> Recommendation {
    recommend_with(chip, gb, 0.78, MemoryBudget::Nothing, false)
}

fn recommend_share(chip: &str, gb: u64, share: f64) -> Recommendation {
    recommend_with(chip, gb, share, MemoryBudget::Nothing, false)
}

fn offers(gb: u64, working_set_share: f64, free_gb: f64) -> Vec<ModelOffer> {
    ModelFit::offers(&profile("M4 Pro", gb, working_set_share, false), (free_gb * 1e9) as i64)
}

fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() <= 0.001, "{actual} is not within 0.001 of {expected}");
}

#[test]
fn test_offers_holo_as_recommended_and_gui_owl_as_small() {
    let result = offers(48, 0.75, 100.0);
    assert_eq!(
        result.iter().map(|offer| offer.rung.id()).collect::<Vec<_>>(),
        ["Holo-3.1-4B-Q4_K_M", "GUI-Owl-1.5-2B-Q4_K_M"]
    );
    assert_eq!(ModelFit::recommended(&result).map(|offer| offer.size), Some(OfferSize::Recommended));
}

#[test]
fn test_recommendation_steps_down_when_the_disk_is_too_small() {
    let result = offers(48, 0.75, 4.0);
    assert_eq!(result[0].blocker, Some(Blocker::Disk { needed_gb: 5.74 }));
    assert_eq!(ModelFit::recommended(&result).map(|offer| offer.size), Some(OfferSize::Small));
}

#[test]
fn test_eight_gigabytes_with_a_small_working_set_blocks_holo_on_memory() {
    let result = offers(8, 0.67, 100.0);
    assert_eq!(result.iter().map(|offer| offer.blocker).collect::<Vec<_>>(), [Some(Blocker::Memory), None]);
    assert_eq!(ModelFit::recommended(&result).map(|offer| offer.size), Some(OfferSize::Small));
}

#[test]
fn test_chip_parsing() {
    assert_eq!(Chip::from_brand_string("Apple M4 Pro"), Chip::new(4, ChipKind::Pro));
    assert_eq!(Chip::from_brand_string("Apple M1"), Chip::new(1, ChipKind::Base));
    assert_eq!(Chip::from_brand_string("Apple M2 Max"), Chip::new(2, ChipKind::Max));
    assert_eq!(Chip::from_brand_string("Apple M3 Ultra"), Chip::new(3, ChipKind::Ultra));
    assert_eq!(Chip::from_brand_string("Apple M5"), Chip::new(5, ChipKind::Base));
    assert_eq!(Chip::from_brand_string("Intel(R) Core(TM) i9"), Chip::new(0, ChipKind::Base));
}

#[test]
fn test_eight_gigabytes_uses_the_two_billion_model_when_four_billion_fails_the_fit_rule() {
    let result = recommend_share("M2", 8, 0.67);
    assert_eq!(result.interactive.id(), "Qwen3.5-2B-UD-Q4_K_XL");
    assert!(result.deep.is_none());
}

#[test]
fn test_eight_gigabytes_uses_the_four_billion_model_only_when_the_fit_rule_passes() {
    let result = recommend_share("M2", 8, 0.78);
    assert_eq!(result.interactive.id(), "Qwen3.5-4B-UD-Q4_K_XL");
    assert!(result.deep.is_none());
}

#[test]
fn test_fit_rule_is_seventy_five_percent_of_the_working_set() {
    let model = ModelRung::qwen35_9b_udq4kxl();
    let limit = (model.active_gb * 1e9 / 0.75) as u64;
    let mut spec = profile("M4 Pro", 16, 0.78, false);
    spec.working_set_bytes = limit - 1_000_000;
    assert!(!ModelFit::fits(&model, &spec));
    spec.working_set_bytes = limit + 1_000_000;
    assert!(ModelFit::fits(&model, &spec));
}

#[test]
fn test_sixteen_gigabytes_splits_older_and_newer_chips() {
    assert_eq!(recommend("M3", 16).interactive.id(), "Qwen3.5-9B-UD-Q4_K_XL");
    assert_eq!(recommend("M4", 16).interactive.id(), "Qwen3.5-9B-UD-Q4_K_XL");
    assert_eq!(recommend("M5", 16).interactive.id(), "Qwen3.5-9B-UD-Q4_K_XL");
    assert_eq!(recommend("M1", 16).interactive.id(), "Qwen3.5-4B-UD-Q4_K_XL");
    assert_eq!(recommend("M2", 16).interactive.id(), "Qwen3.5-4B-UD-Q4_K_XL");
    assert!(recommend("M4", 16).deep.is_none());
}

#[test]
fn test_twenty_four_gigabytes_chip_class_beats_ram() {
    let pro = recommend("M4 Pro", 24);
    let base = recommend("M4", 24);
    assert_eq!(pro.interactive.id(), "Qwen3.5-9B-UD-Q6_K_XL");
    assert_eq!(base.interactive.id(), "Qwen3.5-9B-UD-Q4_K_XL");
    assert!(pro.deep.is_none());
    assert!(base.deep.is_none());
    let ladder: Vec<String> = ModelFit::interactive_ladder().iter().map(ModelRung::id).collect();
    let position = |id: String| ladder.iter().position(|candidate| *candidate == id).unwrap();
    assert_eq!(position(pro.interactive.id()), position(base.interactive.id()) + 1);
}

#[test]
fn test_thirty_two_gigabytes() {
    let result = recommend_share("M2 Max", 32, 0.85);
    assert_eq!(result.interactive.id(), "Qwen3.6-35B-A3B-UD-IQ4_XS");
    assert_eq!(result.deep.map(|deep| deep.id()).as_deref(), Some("Qwen3.8-27B-UD-IQ4_XS"));
}

#[test]
fn test_thirty_two_gigabytes_at_seventy_eight_percent_fails_the_fit_rule_for_the_mixture_model() {
    let result = recommend("M2 Max", 32);
    assert_eq!(result.interactive.id(), "Qwen3.5-9B-UD-Q6_K_XL");
    assert_eq!(result.deep.map(|deep| deep.id()).as_deref(), Some("Qwen3.8-27B-UD-IQ4_XS"));
}

#[test]
fn test_thirty_two_gigabytes_on_a_base_chip_drops_a_rung_and_has_no_deep_lane() {
    let result = recommend_share("M4", 32, 0.85);
    assert_eq!(result.interactive.id(), "Qwen3.5-9B-UD-Q6_K_XL");
    assert!(result.deep.is_none());
}

#[test]
fn test_forty_eight_gigabytes() {
    let result = recommend("M4 Pro", 48);
    assert_eq!(result.interactive.id(), "Qwen3.6-35B-A3B-UD-Q4_K_XL");
    assert_eq!(result.deep.map(|deep| deep.id()).as_deref(), Some("Qwen3.8-27B-UD-Q5_K_XL"));
}

#[test]
fn test_sixty_four_gigabytes() {
    let result = recommend("M5 Pro", 64);
    assert_eq!(result.interactive.id(), "Qwen3.6-35B-A3B-UD-Q6_K");
    assert_eq!(result.deep.map(|deep| deep.id()).as_deref(), Some("Qwen3.8-27B-UD-Q6_K"));
}

#[test]
fn test_ninety_six_gigabytes_and_up() {
    for gb in [96, 128, 192, 512] {
        let result = recommend("M5 Max", gb);
        assert_eq!(result.interactive.id(), "Qwen3.6-35B-A3B-Q8_0");
        assert_eq!(result.deep.map(|deep| deep.id()).as_deref(), Some("Qwen3.8-27B-Q8_0"));
    }
}

#[test]
fn test_odd_memory_sizes_round_down_to_their_tier() {
    assert_eq!(recommend("M3 Pro", 18).interactive.id(), "Qwen3.5-9B-UD-Q4_K_XL");
    assert_eq!(recommend_share("M3 Max", 36, 0.85).interactive.id(), "Qwen3.6-35B-A3B-UD-IQ4_XS");
    assert_eq!(recommend("M4 Max", 128).interactive.id(), "Qwen3.6-35B-A3B-Q8_0");
}

#[test]
fn test_nothing_fits_still_returns_the_smallest_model() {
    assert_eq!(recommend_share("M1", 8, 0.2).interactive.id(), "Qwen3.5-2B-UD-Q4_K_XL");
}

#[test]
fn test_helper_is_apple_foundation_models_when_available() {
    assert_eq!(recommend_with("M4", 16, 0.78, MemoryBudget::Nothing, true).helper, Helper::AppleFoundationModels);
}

#[test]
fn test_helper_falls_back_to_the_small_qwen() {
    let Helper::Model(model) = recommend("M4", 16).helper else { panic!("expected a model helper") };
    assert_eq!(model.id(), "Qwen3.5-0.8B-Q4_K_M");
}

#[test]
fn test_nothing_budget_keeps_nothing_resident() {
    let result = recommend_with("M4 Pro", 48, 0.78, MemoryBudget::Nothing, false);
    assert!(result.resident.is_empty());
    assert_eq!(result.idle_memory_gb, 0.0);
}

#[test]
fn test_up_to_two_gigabytes_keeps_only_the_helper_resident() {
    let apple = recommend_with("M4 Pro", 48, 0.78, MemoryBudget::UpTo2Gb, true);
    assert_eq!(apple.resident, [Lane::Helper]);
    assert_eq!(apple.idle_memory_gb, 0.0);
    let qwen = recommend_with("M4 Pro", 48, 0.78, MemoryBudget::UpTo2Gb, false);
    assert_eq!(qwen.resident, [Lane::Helper]);
    assert_close(qwen.idle_memory_gb, 0.73);
    assert!(qwen.idle_memory_gb <= 2.0);
}

#[test]
fn test_keep_main_model_ready_keeps_one_lane_resident_below_ninety_six_gigabytes() {
    for gb in [8, 16, 24, 32, 48, 64] {
        let result = recommend_with("M4 Pro", gb, 0.85, MemoryBudget::KeepMainReady, false);
        assert_eq!(result.resident, [Lane::Interactive], "{gb} GB");
        assert_close(result.idle_memory_gb, result.interactive.download_gb);
    }
}

#[test]
fn test_keep_main_model_ready_keeps_both_lanes_resident_at_ninety_six_gigabytes() {
    let result = recommend_with("M5 Max", 128, 0.78, MemoryBudget::KeepMainReady, false);
    assert_eq!(result.resident, [Lane::Interactive, Lane::Deep]);
    assert_close(result.idle_memory_gb, 37.8 + 30.0);
}

#[test]
fn test_budget_does_not_change_the_models() {
    let nothing = recommend_with("M4 Pro", 48, 0.78, MemoryBudget::Nothing, false);
    for budget in MemoryBudget::ALL {
        let other = recommend_with("M4 Pro", 48, 0.78, budget, false);
        assert_eq!(other.interactive, nothing.interactive);
        assert_eq!(other.deep, nothing.deep);
        assert_eq!(other.helper, nothing.helper);
    }
}
