use anyhow::{anyhow, Context};
use log::{error, info};
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::Client;
use tokio::sync::{mpsc, oneshot};

enum ActorMessage {
    SendEventWebhook {
        payload: String,
        respond_to: oneshot::Sender<anyhow::Result<()>>,
    },
}

/// The actor struct.
struct WebhookActor {
    receiver: mpsc::Receiver<ActorMessage>,

    destination: String,
    header: Option<WebhookHeader>,
    client: Client,
}

/// Extra request header, e.g. an auth token.
pub type WebhookHeader = (HeaderName, HeaderValue);

/// Build the extra header from its optional `name` and `value`.
///
/// Both unset: no header. One unset: error, a half-configured header is a
/// mistake. The value is marked sensitive to keep it out of debug output.
///
/// Example: `x-vercel-protection-bypass` + token.
pub fn webhook_header(
    name: Option<String>,
    value: Option<String>,
) -> anyhow::Result<Option<WebhookHeader>> {
    let (name, value) = match (name, value) {
        (None, None) => return Ok(None),
        (Some(name), Some(value)) => (name, value),
        _ => {
            return Err(anyhow!(
                "WEBHOOK_HEADER_NAME and WEBHOOK_HEADER_VALUE must be set together"
            ))
        }
    };

    let name = HeaderName::try_from(name).context("WEBHOOK_HEADER_NAME")?;
    let mut value = HeaderValue::try_from(value).context("WEBHOOK_HEADER_VALUE")?;
    value.set_sensitive(true);

    Ok(Some((name, value)))
}

impl WebhookActor {
    /// Create new WebhookActor.
    fn new(
        receiver: mpsc::Receiver<ActorMessage>,
        destination: String,
        header: Option<WebhookHeader>,
    ) -> Self {
        // Create the HTTP client.
        // Add support for compression and set a user agent.
        let client = Client::builder()
            .gzip(true)
            .brotli(true)
            .deflate(true)
            .user_agent(concat!(
                env!("CARGO_PKG_NAME"),
                "/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .unwrap();

        Self {
            receiver,

            client,
            destination,
            header,
        }
    }

    /// Send given `payload` as webhook.
    ///
    /// Payload is expected to be valid JSON.
    /// Request is sent via POST as `application/json`.
    ///
    /// Success status code is expected to be 200.
    pub async fn send_webhook(&self, payload: String) -> anyhow::Result<()> {
        let mut req = self
            .client
            .post(self.destination.clone())
            .body(payload)
            .header("Content-Type", "application/json");

        if let Some((name, value)) = &self.header {
            req = req.header(name, value);
        }

        let res = req.send().await?;

        let status = res.status();
        if status != 200 {
            error!(target: "app::webhook", "Could not send webhook: {}", status);

            return Err(anyhow!("Invalid status code: {}!", status));
        }

        info!(target: "app::webhook", "Relayed message via webhook to {}", self.destination);

        Ok(())
    }

    /// Handle actor messages.
    async fn handle_message(&mut self, msg: ActorMessage) {
        match msg {
            ActorMessage::SendEventWebhook {
                payload,
                respond_to,
            } => {
                let res = self.send_webhook(payload).await;
                _ = respond_to.send(res);
            }
        }
    }
}

/// Run the actor and listen for actor messages.
async fn run_actor(mut actor: WebhookActor) {
    while let Some(msg) = actor.receiver.recv().await {
        actor.handle_message(msg).await;
    }
}

/// The actor handle.
/// Can be used safely across thread boundaries.
/// Just clone the handle.
#[derive(Clone)]
pub struct WebhookActorHandle {
    sender: mpsc::Sender<ActorMessage>,
}

impl WebhookActorHandle {
    /// Create new webhook actor handle.
    pub fn new(destination: String, header: Option<WebhookHeader>) -> Self {
        let (sender, receiver) = mpsc::channel(8);
        let actor = WebhookActor::new(receiver, destination, header);

        // Spawn the single actor instance.
        tokio::spawn(run_actor(actor));

        Self { sender }
    }

    /// Send given `payload` as webhook.
    ///
    /// Payload is expected to be valid JSON.
    /// Request is sent via POST as `application/json`.
    ///
    /// Success status code is expected to be 200.
    pub async fn send_webhook(&self, payload: String) -> anyhow::Result<()> {
        let (tx, rx) = oneshot::channel();
        let msg = ActorMessage::SendEventWebhook {
            payload,
            respond_to: tx,
        };

        _ = self.sender.send(msg).await;
        rx.await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn header_unset() {
        assert!(webhook_header(None, None).unwrap().is_none());
    }

    #[test]
    fn header_set() {
        let (name, value) = webhook_header(some("x-token"), some("secret"))
            .unwrap()
            .unwrap();

        assert_eq!(name, "x-token");
        assert_eq!(value, "secret");
        assert!(value.is_sensitive());
    }

    #[test]
    fn header_half_set() {
        assert!(webhook_header(some("x-token"), None).is_err());
        assert!(webhook_header(None, some("secret")).is_err());
    }

    #[test]
    fn header_invalid() {
        assert!(webhook_header(some("bad name"), some("secret")).is_err());
        assert!(webhook_header(some("x-token"), some("bad\nvalue")).is_err());
    }
}
