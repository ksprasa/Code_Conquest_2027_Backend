//! Tiny `{{placeholder}}` template renderer. Values are HTML-escaped for html templates.

const OTP_HTML: &str = include_str!("../../templates/otp.html");
const OTP_TEXT: &str = include_str!("../../templates/otp.txt");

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

pub struct OtpMail {
    pub subject: String,
    pub html: String,
    pub text: String,
}

pub fn otp_mail(app_name: &str, name: &str, code: &str, expiry_minutes: u64) -> OtpMail {
    let minutes = expiry_minutes.to_string();
    let vars = [
        ("app_name", app_name),
        ("name", name),
        ("otp", code),
        ("expiry_minutes", minutes.as_str()),
    ];
    OtpMail {
        subject: format!("{code} is your {app_name} verification code"),
        html: render(OTP_HTML, &vars, true),
        text: render(OTP_TEXT, &vars, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_every_placeholder_and_escapes() {
        let m = otp_mail("Harbor", "<b>Al</b>", "123456", 5);
        assert!(m.html.contains("123456") && m.html.contains("&lt;b&gt;Al"));
        assert!(!m.html.contains("{{") && !m.text.contains("{{"));
        assert!(m.text.contains("5 minutes"));
    }
}
