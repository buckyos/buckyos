//! Notifications to the user through msg-center System Notify (`notify.send`, a `notice`).

use async_trait::async_trait;

#[async_trait]
pub trait Notifier: Send + Sync {
    async fn notify(&self, user: &str, title: &str, message: &str, key: &str) -> Result<(), String>;
}

/// The zone's msg-center, called with the service session (`frame` may write `obj://msg-center/notify`).
pub struct SystemNotify;

#[async_trait]
impl Notifier for SystemNotify {
    async fn notify(&self, user: &str, title: &str, message: &str, key: &str) -> Result<(), String> {
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_msg_center_client().await.map_err(|e| e.to_string())?;
        let mut req = buckyos_api::NotifySendReq::notice(user, title, message, key);
        req.source = Some(buckyos_api::NotifySource { link: Some("/homestation".into()), ..Default::default() });
        client.notify_send(req).await.map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Records what would be sent (tests).
#[derive(Default)]
pub struct RecordingNotifier(pub std::sync::Mutex<Vec<(String, String, String, String)>>);

#[async_trait]
impl Notifier for RecordingNotifier {
    async fn notify(&self, user: &str, title: &str, message: &str, key: &str) -> Result<(), String> {
        self.0.lock().unwrap().push((user.into(), title.into(), message.into(), key.into()));
        Ok(())
    }
}
