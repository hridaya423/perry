//! The on-device language model, in place of FoundationModels' `SystemLanguageModel`.

use futures::stream::BoxStream;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDeviceModelError(pub String);

impl std::fmt::Display for OnDeviceModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OnDeviceModelError {}

pub trait OnDeviceModel: Send + Sync {
    fn is_available(&self) -> bool;
    /// Streams growing snapshots of the whole response, as `LanguageModelSession.streamResponse`.
    fn stream_response(
        &self,
        instructions: &str,
        prompt: &str,
    ) -> BoxStream<'static, Result<String, OnDeviceModelError>>;
}

/// Windows and Linux ship no system language model; this reports it unavailable. Perry's
/// on-device model there is the local brain (perry-engine `brain::local`, llama-server), which
/// perry-platform cannot reach; an adapter belongs in perry-engine, not a second runtime here.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoOnDeviceModel;

impl OnDeviceModel for NoOnDeviceModel {
    fn is_available(&self) -> bool {
        false
    }

    fn stream_response(
        &self,
        _instructions: &str,
        _prompt: &str,
    ) -> BoxStream<'static, Result<String, OnDeviceModelError>> {
        Box::pin(futures::stream::once(async {
            Err(OnDeviceModelError("FoundationModels is not available on this SDK".into()))
        }))
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    use futures::stream::BoxStream;

    use super::{OnDeviceModel, OnDeviceModelError};

    /// Replies with fixed snapshots and records each prompt.
    #[derive(Debug, Default)]
    pub struct ScriptedOnDeviceModel {
        pub snapshots: Vec<String>,
        pub prompts: std::sync::Mutex<Vec<(String, String)>>,
    }

    impl OnDeviceModel for ScriptedOnDeviceModel {
        fn is_available(&self) -> bool {
            true
        }

        fn stream_response(
            &self,
            instructions: &str,
            prompt: &str,
        ) -> BoxStream<'static, Result<String, OnDeviceModelError>> {
            self.prompts.lock().unwrap().push((instructions.into(), prompt.into()));
            Box::pin(futures::stream::iter(self.snapshots.clone().into_iter().map(Ok)))
        }
    }
}
