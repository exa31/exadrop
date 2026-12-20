use tokio::sync::broadcast;

#[derive(Clone)]
pub struct RealtimeHub {
    sender: broadcast::Sender<String>,
}

impl RealtimeHub {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self { sender }
    }

    pub fn sender(&self) -> broadcast::Sender<String> {
        self.sender.clone()
    }

    /// Broadcasts a message to all connected SSE/WebSocket subscribers.
    pub async fn broadcast(&self, message: impl Into<String>) {
        let _ = self.sender.send(message.into());
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.sender.subscribe()
    }
}

impl Default for RealtimeHub {
    fn default() -> Self {
        Self::new(1024)
    }
}
