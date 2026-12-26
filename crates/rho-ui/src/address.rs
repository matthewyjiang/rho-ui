//! What the page's address holds after its `#`, which a browser sends to no
//! server: the session on screen, so a link opens it, and until the page
//! takes it, the server's token.
//!
//! `#session=ID` is a session of the server's machine, and
//! `#session=ID&machine=MACHINE` one of another machine ([`SessionLink`]). The
//! names and values are encoded as in a form.

use rho_ui_core::SessionId;
use url::form_urlencoded::{parse, Serializer};

use crate::app::SessionLink;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Address {
    pub(crate) token: Option<String>,
    pub(crate) session: Option<SessionLink>,
}

impl Address {
    /// Reads `fragment`, with or without its `#`. What it doesn't know it
    /// leaves out.
    pub(crate) fn read(fragment: &str) -> Self {
        let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
        let value = |name: &str| {
            parse(fragment.as_bytes())
                .find(|(key, value)| key == name && !value.is_empty())
                .map(|(_, value)| value.into_owned())
        };
        Self {
            token: value("token"),
            session: value("session").map(|id| SessionLink {
                session: SessionId::from(id.as_str()),
                machine: value("machine"),
            }),
        }
    }

    /// What comes after the `#`; empty if it holds nothing.
    pub(crate) fn fragment(&self) -> String {
        let mut fragment = Serializer::new(String::new());
        if let Some(token) = &self.token {
            fragment.append_pair("token", token);
        }
        if let Some(SessionLink { session, machine }) = &self.session {
            fragment.append_pair("session", session.as_str());
            if let Some(machine) = machine {
                fragment.append_pair("machine", machine);
            }
        }
        fragment.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link opens the session it was copied from, on its machine, and the
    /// URL that `rho-ui serve` prints still gives its token whole.
    #[test]
    fn an_address_reads_as_it_was_written() {
        let on = |machine: Option<&str>| {
            Some(SessionLink {
                session: SessionId::from("a&b=c d"),
                machine: machine.map(str::to_owned),
            })
        };
        for (token, session, fragment) in [
            (None, None, ""),
            (Some("0af3"), None, "token=0af3"),
            (None, on(None), "session=a%26b%3Dc+d"),
            (
                Some("0af3"),
                on(Some("me@box:22")),
                "token=0af3&session=a%26b%3Dc+d&machine=me%40box%3A22",
            ),
        ] {
            let address = Address {
                token: token.map(str::to_owned),
                session,
            };
            assert_eq!(address.fragment(), fragment);
            assert_eq!(Address::read(&format!("#{fragment}")), address);
        }
    }

    /// Anything else after the `#` is no session, and stops nothing.
    #[test]
    fn other_fragments_name_no_session() {
        for fragment in ["", "#", "#top", "#session=", "#machine=box", "#%zz=&&="] {
            assert_eq!(Address::read(fragment), Address::default(), "{fragment}");
        }
    }
}
