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
    app_name: String,
}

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
        Ok(Self { transport, from, app_name: cfg.from_name.clone() })
    }

    pub async fn send_otp(
        &self,
        to_mail: &str,
        to_name: &str,
        code: &str,
        expiry_minutes: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mail = template::otp_mail(&self.app_name, to_name, code, expiry_minutes);
        self.send(to_mail, mail).await
    }

    /// Tells a teammate they've been put on a team.
    pub async fn send_invite(
        &self,
        to_mail: &str,
        to_name: &str,
        captain: &str,
        team: &str,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mail = template::invite_mail(&self.app_name, to_name, captain, team);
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
