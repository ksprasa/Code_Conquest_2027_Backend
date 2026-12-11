use std::{
    env, 
    net::SocketAddr, 
    time::Duration
};


pub struct ConnectionConfig {
    pub host: String,
    pub port: u16,
    pub addr: SocketAddr,
}

#[derive(Clone)]
pub struct AuthConfig {
    pub jwt_secret: String,
    pub otp_expiry: Duration,
    pub session_expiry: Duration,
}

#[derive(Clone)]
pub struct MailConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub from_address: String,
    pub from_name: String,
    /// Public site URL, used for links in emails (e.g. the teammate join page).
    pub site_url: String,
}

/// Feature switches and admin access, read from optional env vars.
#[derive(Clone)]
pub struct FeatureConfig {
    /// `SUBMISSIONS_OPEN=true` lets teams upload/activate bots. Off by default.
    pub submissions_open: bool,
    /// `REGISTRATIONS_OPEN=true` allows new accounts and teammate invites (signup, join,
    /// invite). Off by default: registration is closed.
    pub registrations_open: bool,
    /// `ADMIN_TOKEN` (16+ chars) enables /api/admin/*. Unset = admin routes disabled.
    pub admin_token: Option<String>,
}

pub struct ServerConfig {
    pub connection: ConnectionConfig,
    pub features: FeatureConfig,
    pub auth: AuthConfig,
    pub mail: MailConfig,
    pub db_url :String,
}



fn required(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("{name} environment variable is not set"))
}

fn required_secs(name: &str) -> Result<Duration, String> {
    let secs = required(name)?
        .parse::<u64>()
        .map_err(|e| format!("{name} must be a number of seconds: {e}"))?;
    Ok(Duration::from_secs(secs))
}

impl ServerConfig {
    pub fn load() -> Result<Self, String> {
        let host = required("SERVER_HOST")?;

        let port: u16 = required("SERVER_PORT")?
            .parse()
            .map_err(|_| "SERVER_PORT is not a valid u16 number".to_string())?;

        let addr: SocketAddr = format!("{host}:{port}")
            .parse()
            .map_err(|_| "Invalid SERVER_HOST and SERVER_PORT combination".to_string())?;

        let jwt_secret = required("JWT_SECRET")?;
        let otp_expiry = required_secs("OTP_EXPIRY")?;
        let session_expiry = required_secs("SESSION_EXPIRY")?;

        let db_url = required("DATABASE_URL")?;

        let mail = MailConfig {
            host: required("SMTP_HOST")?,
            port: required("SMTP_PORT")?
                .parse()
                .map_err(|_| "SMTP_PORT is not a valid u16 number".to_string())?,
            username: required("SMTP_USERNAME")?,
            password: required("SMTP_PASSWORD")?,
            from_address: required("MAIL_FROM")?,
            from_name: env::var("MAIL_FROM_NAME").unwrap_or_else(|_| "Code Conquest".to_string()),
            site_url: env::var("CLIENT_ORIGIN")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "https://code-conquest.shaastra.org".to_string())
                .trim()
                .trim_end_matches('/')
                .to_string(),
        };

        let submissions_open = env::var("SUBMISSIONS_OPEN")
            .map(|v| matches!(v.trim().to_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);
        let registrations_open = env::var("REGISTRATIONS_OPEN")
            .map(|v| matches!(v.trim().to_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);
        let admin_token = env::var("ADMIN_TOKEN").ok().filter(|t| !t.trim().is_empty());
        if let Some(t) = &admin_token {
            if t.len() < 16 {
                return Err("ADMIN_TOKEN must be at least 16 characters".to_string());
            }
        }

        Ok(ServerConfig {
            connection: ConnectionConfig { host, port, addr },
            features: FeatureConfig { submissions_open, registrations_open, admin_token },
            auth: AuthConfig {
                jwt_secret,
                otp_expiry,
                session_expiry,
            },
            mail,
            db_url
        })
    }
}