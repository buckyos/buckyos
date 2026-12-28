//! Notifications to the user through msg-center System Notify (`notify.send`, a `notice`).

use async_trait::async_trait;

#[async_trait]
pub trait Notifier: Send + Sync {
    async fn notify(&self, req: buckyos_api::NotifySendReq) -> Result<(), String>;
}

/// The zone's msg-center, called with the service session (`frame` may write `obj://msg-center/notify`).
pub struct SystemNotify;

#[async_trait]
impl Notifier for SystemNotify {
    async fn notify(&self, req: buckyos_api::NotifySendReq) -> Result<(), String> {
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_msg_center_client().await.map_err(|e| e.to_string())?;
        client.notify_send(req).await.map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Records what would be sent (tests).
#[derive(Default)]
pub struct RecordingNotifier(pub std::sync::Mutex<Vec<(String, String, String, String)>>, pub std::sync::Mutex<Vec<buckyos_api::NotifySendReq>>);

#[async_trait]
impl Notifier for RecordingNotifier {
    async fn notify(&self, req: buckyos_api::NotifySendReq) -> Result<(), String> {
        self.0.lock().unwrap().push((req.to_user.clone(), req.prompt.title.clone().unwrap_or_default(), req.prompt.message.clone().unwrap_or_default(), req.idempotency_key.clone()));
        self.1.lock().unwrap().push(req);
        Ok(())
    }
}
