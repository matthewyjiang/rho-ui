//! rho-ui-core's own words for what the app shows, so the app says what
//! the desktop says without repeating it.

use rho_ui_core::CertificateProblem;

/// The end of a sentence about a bridge's certificate, as rho-ui-core's
/// `Display` words `problem`: "expired", "is for another name".
#[uniffi::export]
pub fn certificate_words(problem: &CertificateProblem) -> String {
    problem.to_string()
}
