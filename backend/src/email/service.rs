use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};

use crate::rpc::circuit_breaker::{integration_circuit_breaker, SharedCircuitBreaker};

pub struct EmailService {
    smtp_host: String,
    smtp_user: String,
    smtp_pass: String,
    breaker: SharedCircuitBreaker,
}

impl EmailService {
    #[must_use]
    pub fn new(smtp_host: String, smtp_user: String, smtp_pass: String) -> Self {
        Self {
            smtp_host,
            smtp_user,
            smtp_pass,
            breaker: integration_circuit_breaker("email_smtp"),
        }
    }

    pub fn send_html(&self, to: &str, subject: &str, html: &str) -> anyhow::Result<()> {
        self.send_html_with_headers(to, subject, html, &[])
    }

    /// Send an HTML email with extra raw headers (e.g. `List-Unsubscribe`).
    pub fn send_html_with_headers(
        &self,
        to: &str,
        subject: &str,
        html: &str,
        headers: &[(&str, String)],
    ) -> anyhow::Result<()> {
        let mut builder = Message::builder()
            .from(self.smtp_user.parse()?)
            .to(to.parse()?)
            .subject(subject)
            .header(ContentType::TEXT_HTML);
        for (name, value) in headers {
            let name = HeaderName::new_from_ascii((*name).to_string())
                .map_err(|e| anyhow::anyhow!("Invalid email header name {name:?}: {e}"))?;
            builder = builder.raw_header(HeaderValue::new(name, value.clone()));
        }
        let email = builder.body(html.to_string())?;

        let creds = Credentials::new(self.smtp_user.clone(), self.smtp_pass.clone());
        let mailer = SmtpTransport::relay(&self.smtp_host)?
            .credentials(creds)
            .build();

        self.breaker
            .call_sync(|| mailer.send(&email).map(|_| ()).map_err(anyhow::Error::from))
            .map_err(crate::rpc::CallError::into_anyhow)
    }
}
