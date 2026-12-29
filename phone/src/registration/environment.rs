use std::{fs, io::ErrorKind, path::Path};

use rho_mobile_core::PushEnvironment;
use serde::Deserialize;
use yasna::{ASN1Error, ASN1ErrorKind, ASN1Result, BERReader, Tag};

#[derive(Deserialize)]
struct Profile {
    #[serde(rename = "Entitlements")]
    entitlements: Entitlements,
}

#[derive(Deserialize)]
struct Entitlements {
    #[serde(rename = "aps-environment")]
    environment: String,
}

pub(super) fn installed(bundle: &Path) -> Option<PushEnvironment> {
    let path = bundle.join("embedded.mobileprovision");
    match fs::symlink_metadata(&path) {
        // Store distribution can remove the profile. A present but unreadable
        // profile (including a dangling symlink) isn't evidence of production.
        Err(error) if error.kind() == ErrorKind::NotFound && bundle.is_dir() => {
            return Some(PushEnvironment::Production);
        }
        Ok(metadata) if metadata.is_file() => {}
        _ => return None,
    }
    let bytes = fs::read(path).ok()?;
    let payload = yasna::parse_ber(&bytes, content_info).ok()?;
    let profile: Profile = plist::from_bytes(&payload).ok()?;
    match profile.entitlements.environment.as_str() {
        "development" => Some(PushEnvironment::Sandbox),
        "production" => Some(PushEnvironment::Production),
        _ => None,
    }
}

// RFC 5652 ContentInfo → SignedData → EncapsulatedContentInfo. Extract only
// id-data, never a plist found elsewhere in the envelope. iOS verifies the
// installed app; this reads the profile, not the app's signed entitlements.
const SIGNED_DATA: &[u64] = &[1, 2, 840, 113_549, 1, 7, 2];
const DATA: &[u64] = &[1, 2, 840, 113_549, 1, 7, 1];

fn content_info(reader: BERReader<'_, '_>) -> ASN1Result<Vec<u8>> {
    reader.read_sequence(|info| {
        if info.next().read_oid()?.components() != SIGNED_DATA {
            return Err(ASN1Error::new(ASN1ErrorKind::Invalid));
        }
        info.next().read_tagged(Tag::context(0), signed_data)
    })
}

fn signed_data(reader: BERReader<'_, '_>) -> ASN1Result<Vec<u8>> {
    reader.read_sequence(|signed| {
        signed.next().read_u64()?; // version
        signed
            .next()
            .read_set_of(|item| item.read_der().map(drop))?;
        let payload = signed.next().read_sequence(|content| {
            if content.next().read_oid()?.components() != DATA {
                return Err(ASN1Error::new(ASN1ErrorKind::Invalid));
            }
            content
                .next()
                .read_tagged(Tag::context(0), |data| data.read_bytes())
        })?;
        // Certificates and revocation lists are optional implicit SETs.
        for tag in [Tag::context(0), Tag::context(1)] {
            signed.read_optional(|field| {
                field.read_tagged_implicit(tag, |set| {
                    set.read_set_of(|item| item.read_der().map(drop))
                })
            })?;
        }
        signed
            .next()
            .read_set_of(|item| item.read_der().map(drop))?;
        Ok(payload)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yasna::models::ObjectIdentifier;

    fn profile(fields: &str) -> Vec<u8> {
        let xml = format!(
            r#"<?xml version="1.0"?><plist version="1.0"><dict>
            <key>aps-environment</key><string>production</string>
            <key>Entitlements</key><dict>{fields}</dict></dict></plist>"#
        );
        yasna::construct_der(|writer| {
            writer.write_sequence(|info| {
                info.next()
                    .write_oid(&ObjectIdentifier::from_slice(SIGNED_DATA));
                info.next().write_tagged(Tag::context(0), |writer| {
                    writer.write_sequence(|signed| {
                        signed.next().write_u64(1);
                        signed.next().write_set_of(|_| {});
                        signed.next().write_sequence(|content| {
                            content
                                .next()
                                .write_oid(&ObjectIdentifier::from_slice(DATA));
                            content.next().write_tagged(Tag::context(0), |data| {
                                data.write_bytes(xml.as_bytes())
                            });
                        });
                        signed.next().write_set_of(|_| {});
                    })
                });
            })
        })
    }

    const DEVELOPMENT: &str = "<key>aps-environment</key><string>development</string>";
    const PRODUCTION: &str = "<key>aps-environment</key><string>production</string>";

    #[test]
    fn only_an_absent_profile_defaults_to_production() -> std::io::Result<()> {
        let bundle = tempfile::tempdir()?;
        let path = bundle.path().join("embedded.mobileprovision");
        assert_eq!(installed(bundle.path()), Some(PushEnvironment::Production));
        fs::write(&path, profile(DEVELOPMENT))?;
        assert_eq!(installed(bundle.path()), Some(PushEnvironment::Sandbox));
        fs::write(&path, profile(PRODUCTION))?;
        assert_eq!(installed(bundle.path()), Some(PushEnvironment::Production));
        fs::remove_file(&path)?;
        fs::create_dir(path)?;
        assert_eq!(installed(bundle.path()), None);
        Ok(())
    }

    #[test]
    fn ambiguous_or_truncated_profiles_disable_registration() -> std::io::Result<()> {
        let bundle = tempfile::tempdir()?;
        let mut truncated = profile(DEVELOPMENT);
        truncated.pop(); // Complete plist, incomplete CMS envelope.
        for bytes in [
            truncated,
            profile(""),
            profile("<key>aps-environment</key><string>unknown</string>"),
            profile(&format!("{DEVELOPMENT}{PRODUCTION}")),
            [profile(DEVELOPMENT), profile(PRODUCTION)].concat(),
        ] {
            fs::write(bundle.path().join("embedded.mobileprovision"), bytes)?;
            assert_eq!(installed(bundle.path()), None);
        }
        Ok(())
    }
}
