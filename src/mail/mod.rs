//! SMTP delivery. Templates live in `templates/`, rendering in `template.rs`.

mod template;

use lettre::{
    message::{header::ContentType, Mailbox, MultiPart, SinglePart},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};

use crate::config::MailConfig;

#[derive(Clone)]
pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    site_url: String,
}

/// The event name used inside every email, whatever the sender's display name is.
pub const APP_NAME: &str = "Code Conquest";

impl Mailer {
    pub fn new(cfg: &MailConfig) -> Result<Self, Box<dyn std::error::Error>> {
        // 465 = implicit TLS, anything else (587) = STARTTLS
        let builder = if cfg.port == 465 {
            AsyncSmtpTransport::<Tokio1Executor>::relay(&cfg.host)?
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&cfg.host)?
        };
        let transport = builder
            .port(cfg.port)
            .credentials(Credentials::new(cfg.username.clone(), cfg.password.clone()))
            .build();

        let from = Mailbox::new(Some(cfg.from_name.clone()), cfg.from_address.parse()?);
        Ok(Self { transport, from, site_url: cfg.site_url.clone() })
    }

    pub async fn send_otp(
        &self,
        to_mail: &str,
        to_name: &str,
        code: &str,
        expiry_minutes: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mail = template::otp_mail(APP_NAME, to_name, code, expiry_minutes);
        self.send(to_mail, mail).await
    }

    /// Tells a teammate they've been put on a team and links them to the join page,
    /// where they create their own login.
    pub async fn send_invite(
        &self,
        to_mail: &str,
        to_name: &str,
        captain: &str,
        team: &str,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let join_url = format!("{}/join?email={}", self.site_url, percent_encode(to_mail));
        let mail = template::invite_mail(APP_NAME, to_name, to_mail, captain, team, &join_url);
        self.send(to_mail, mail).await
    }

    async fn send(
        &self,
        to_mail: &str,
        mail: template::RenderedMail,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let msg = Message::builder()
            .from(self.from.clone())
            .to(to_mail.parse()?)
            .subject(mail.subject)
            .multipart(
                MultiPart::alternative()
                    .singlepart(SinglePart::builder().header(ContentType::TEXT_PLAIN).body(mail.text))
                    .singlepart(SinglePart::builder().header(ContentType::TEXT_HTML).body(mail.html)),
            )?;
        self.transport.send(msg).await?;
        Ok(())
    }
}

/// Percent-encode everything but RFC 3986 unreserved characters (for query values).
fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn percent_encodes_emails() {
        assert_eq!(super::percent_encode("a.b+c@x.org"), "a.b%2Bc%40x.org");
    }
}
