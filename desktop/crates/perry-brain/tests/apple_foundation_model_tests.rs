use std::sync::Arc;

use perry_brain::providers::apple_foundation_model::AppleFoundationModelProvider;
use perry_platform::on_device_model::NoOnDeviceModel;
use perry_platform::on_device_model::testing::ScriptedOnDeviceModel;

#[tokio::test]
async fn test_respond_returns_the_last_snapshot_and_passes_the_instructions() {
    let model =
        Arc::new(ScriptedOnDeviceModel { snapshots: vec!["Hel".into(), "Hello there".into()], ..Default::default() });
    let provider = AppleFoundationModelProvider::new(model.clone());
    assert_eq!(provider.respond("Say hello", Some("Be brief.")).await.unwrap(), "Hello there");
    assert_eq!(provider.respond("Again", None).await.unwrap(), "Hello there");
    assert_eq!(
        *model.prompts.lock().unwrap(),
        [("Be brief.".to_owned(), "Say hello".to_owned()), (String::new(), "Again".to_owned())]
    );
}

#[tokio::test]
async fn test_respond_fails_where_no_on_device_model_exists() {
    let error = AppleFoundationModelProvider::new(Arc::new(NoOnDeviceModel)).respond("hi", None).await.unwrap_err();
    assert_eq!(error.to_string(), "FoundationModels is not available on this SDK");
}
