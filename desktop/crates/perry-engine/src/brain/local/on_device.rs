//! The on-device model on Windows and Linux: the bundled local brain behind the
//! `OnDeviceModel` seam that macOS fills with Apple's system model.

use std::sync::Arc;

use futures::StreamExt;
use futures::stream::BoxStream;
use perry_brain::model_types::{ModelEvent, ModelMessage, ModelProvider, ModelRequest, ModelTier};
use perry_platform::on_device_model::{OnDeviceModel, OnDeviceModelError};

use crate::brain::local::provider::LocalEngineProvider;

pub type LocalLookup = Arc<dyn Fn() -> Option<LocalEngineProvider> + Send + Sync>;

/// Available while the bundled local brain is installed; answers through it.
pub struct LocalBrainModel {
    local: LocalLookup,
}

impl LocalBrainModel {
    pub fn new(local: LocalLookup) -> Self {
        Self { local }
    }
}

impl OnDeviceModel for LocalBrainModel {
    fn is_available(&self) -> bool {
        (self.local)().is_some()
    }

    fn stream_response(
        &self,
        instructions: &str,
        prompt: &str,
    ) -> BoxStream<'static, Result<String, OnDeviceModelError>> {
        let Some(provider) = (self.local)() else {
            let error = OnDeviceModelError("The local brain isn’t installed.".into());
            return futures::stream::once(async move { Err(error) }).boxed();
        };
        let request =
            ModelRequest::new(vec![ModelMessage::user_text(prompt)]).system(instructions).tier(ModelTier::Fast);
        provider
            .stream(request)
            .scan(String::new(), |text, event| {
                let item = match event {
                    Ok(ModelEvent::TextDelta(delta)) => {
                        text.push_str(&delta);
                        Some(Some(Ok(text.clone())))
                    }
                    Ok(ModelEvent::Done(_)) => None,
                    Ok(_) => Some(None),
                    Err(error) => Some(Some(Err(OnDeviceModelError(error.to_string())))),
                };
                futures::future::ready(item)
            })
            .filter_map(futures::future::ready)
            .boxed()
    }
}
