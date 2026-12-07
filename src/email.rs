//! Optional SMTP log email (the original's "SendLog"). Sends the run log to the configured
//! recipients after a job, if enabled and the result matches the "send which" filter.

use anyhow::{anyhow, Context, Result};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};

use crate::config::EmailSettings;

/// Expand `%UserName%` / `%ComputerName%` placeholders in a subject line.
fn expand_subject(s: &str) -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let comp = std::env::var("COMPUTERNAME").unwrap_or_default();
    s.replace("%UserName%", &user)
        .replace("%ComputerName%", &comp)
}

/// Should a run with this many warnings/errors be sent, per the `send_which` filter?
pub fn should_send(cfg: &EmailSettings, warnings: u32, errors: u32) -> bool {
    if !cfg.enabled {
        return false;
    }
    match cfg.send_which.as_str() {
        "errors" => errors > 0,
        "warnings" => warnings > 0 || errors > 0,
        _ => true, // "all" or unset
    }
}

/// Send the log file as the body. `password` is the clear SMTP password (decrypted by the
/// caller from `password_protected`); pass an empty string when auth isn't required.
pub fn send_log(cfg: &EmailSettings, password: &str, log_path: &std::path::Path) -> Result<()> {
    if cfg.sender.is_empty() || cfg.recipients.is_empty() {
        return Err(anyhow!("sender and recipients are required"));
    }
    let body = std::fs::read_to_string(log_path).unwrap_or_default();
    let subject = expand_subject(&cfg.subject);

    let mut builder = Message::builder()
        .from(cfg.sender.parse().context("bad sender address")?)
        .subject(if subject.is_empty() { "SafeHarbor backup log".into() } else { subject });
    for rcpt in cfg.recipients.split([';', ',']).map(str::trim).filter(|s| !s.is_empty()) {
        builder = builder.to(rcpt.parse().with_context(|| format!("bad recipient '{rcpt}'"))?);
    }
    let email = builder.body(body).context("building message")?;

    let mut tx = SmtpTransport::relay(&cfg.smtp_host)
        .context("resolving SMTP host")?
        .port(if cfg.smtp_port == 0 { 587 } else { cfg.smtp_port });
    if cfg.auth_required {
        tx = tx.credentials(Credentials::new(cfg.username.clone(), password.to_string()));
    }
    tx.build().send(&email).context("sending email")?;
    Ok(())
}
