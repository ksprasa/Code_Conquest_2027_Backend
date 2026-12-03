//! Tiny `{{placeholder}}` template renderer. Values are HTML-escaped for html templates.

const OTP_HTML: &str = include_str!("../../templates/otp.html");
const OTP_TEXT: &str = include_str!("../../templates/otp.txt");
const INVITE_HTML: &str = include_str!("../../templates/invite.html");
const INVITE_TEXT: &str = include_str!("../../templates/invite.txt");

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render(template: &str, vars: &[(&str, &str)], escape: bool) -> String {
    let mut out = template.to_owned();
    for (key, value) in vars {
        let value = if escape { escape_html(value) } else { (*value).to_owned() };
        out = out.replace(&format!("{{{{{key}}}}}"), &value);
    }
    out
}

pub struct RenderedMail {
    pub subject: String,
    pub html: String,
    pub text: String,
}

pub fn otp_mail(app_name: &str, name: &str, code: &str, expiry_minutes: u64) -> RenderedMail {
    let minutes = expiry_minutes.to_string();
    let vars = [
        ("app_name", app_name),
        ("name", name),
        ("otp", code),
        ("expiry_minutes", minutes.as_str()),
    ];
    RenderedMail {
        subject: format!("{code} is your {app_name} verification code"),
        html: render(OTP_HTML, &vars, true),
        text: render(OTP_TEXT, &vars, false),
    }
}

pub fn invite_mail(
    app_name: &str,
    name: &str,
    email: &str,
    captain: &str,
    team: &str,
    join_url: &str,
) -> RenderedMail {
    let vars = [
        ("app_name", app_name),
        ("name", name),
        ("email", email),
        ("captain", captain),
        ("team", team),
        ("join_url", join_url),
    ];
    RenderedMail {
        subject: format!("You've been added to team {team} for {app_name}"),
        html: render(INVITE_HTML, &vars, true),
        text: render(INVITE_TEXT, &vars, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_every_placeholder_and_escapes() {
        let m = otp_mail("Code Conquest", "<b>Al</b>", "123456", 5);
        assert!(m.html.contains("123456") && m.html.contains("&lt;b&gt;Al"));
        assert!(!m.html.contains("{{") && !m.text.contains("{{"));
        assert!(m.text.contains("5 minutes"));
    }

    #[test]
    fn invite_fills_every_placeholder_and_escapes() {
        let m = invite_mail("Code Conquest", "Bob", "bob@x.org", "<i>Al</i>", "Byte Me", "https://x/join?email=bob%40x.org");
        assert!(m.html.contains("Byte Me") && m.html.contains("&lt;i&gt;Al"));
        assert!(m.html.contains("https://x/join?email=bob%40x.org") && m.text.contains("bob@x.org"));
        assert!(!m.text.contains("reply"));
        assert!(!m.html.contains("{{") && !m.text.contains("{{"));
        assert!(m.subject.contains("Byte Me"));
    }
}
