use std::sync::{Arc, Mutex};

use ::windows::Data::Xml::Dom::XmlDocument;
use ::windows::Foundation::TypedEventHandler;
use ::windows::UI::Notifications::{
    NotificationSetting, ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
};
use ::windows::core::{HSTRING, IInspectable, Interface};

use super::toast::{parse_activation, toast_xml};
use super::{Notification, NotificationResponse, Notifier};
use crate::login_item::windows::set_string;
use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;

const KEPT_TOASTS: usize = 64;

fn failed(error: ::windows::core::Error) -> ServiceError {
    ServiceError::Failed(error.to_string())
}

/// Toasts through `ToastNotificationManager` under an AppUserModelID registered for the current
/// user (`HKCU\Software\Classes\AppUserModelId\<id>`), which an unpackaged app needs. A button or
/// a click reaches `responses` while Perry runs; a toast clicked after Perry quit is not
/// delivered.
pub struct SystemNotifier {
    notifier: ToastNotifier,
    toasts: Mutex<Vec<ToastNotification>>,
    subscribers: Arc<Subscribers<NotificationResponse>>,
}

impl SystemNotifier {
    pub fn new(app_user_model_id: &str, display_name: &str) -> ServiceResult<Self> {
        set_string(&format!(r"Software\Classes\AppUserModelId\{app_user_model_id}"), "DisplayName", display_name)?;
        crate::com::keep_open();
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_user_model_id)).map_err(failed)?;
        Ok(Self { notifier, toasts: Mutex::new(Vec::new()), subscribers: Arc::new(Subscribers::default()) })
    }
}

impl Notifier for SystemNotifier {
    fn post(&self, notification: Notification) -> ServiceResult<()> {
        if self.notifier.Setting().map_err(failed)? != NotificationSetting::Enabled {
            return Err(ServiceError::Denied("notifications are off".into()));
        }
        let document = XmlDocument::new().map_err(failed)?;
        document.LoadXml(&HSTRING::from(toast_xml(&notification))).map_err(failed)?;
        let toast = ToastNotification::CreateToastNotification(&document).map_err(failed)?;
        let subscribers = self.subscribers.clone();
        toast
            .Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, arguments| {
                let activation = arguments.as_ref().and_then(|arguments| arguments.cast::<ToastActivatedEventArgs>().ok());
                if let Some(response) = activation
                    .and_then(|activation| activation.Arguments().ok())
                    .and_then(|text| parse_activation(&text.to_string_lossy()))
                {
                    subscribers.send(response);
                }
                Ok(())
            }))
            .map_err(failed)?;
        self.notifier.Show(&toast).map_err(failed)?;
        let mut toasts = self.toasts.lock().unwrap_or_else(|poison| poison.into_inner());
        toasts.push(toast);
        if toasts.len() > KEPT_TOASTS {
            toasts.remove(0);
        }
        Ok(())
    }

    fn responses(&self) -> Events<NotificationResponse> {
        self.subscribers.subscribe()
    }
}
