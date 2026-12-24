//! Add machine only. russh verifies the exchange signature before calling
//! the handler. Do not let it proceed to authentication until the approved
//! key is also one a fresh, ordinary connection would accept.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    path::Path,
};

use russh::keys::{HashAlg, PublicKey};

use super::{lookup_name, read_listings, verdict, HostKeyOffer, Resolved, SshProblem, Verdict};
use crate::ssh::config::literal;

pub(super) fn verify(
    route: &Resolved,
    key: &PublicKey,
    trust: Option<&HostKeyOffer>,
) -> Result<(), SshProblem> {
    let name = lookup_name(route);
    let offer = HostKeyOffer {
        name,
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    };
    if trust.is_some_and(|approved| approved != &offer) {
        return Err(SshProblem::Changed);
    }
    if !literal(&route.hostname)
        || route
            .host_key_alias
            .as_deref()
            .is_some_and(|alias| !literal(alias))
    {
        return Err(SshProblem::Failed("Invalid SSH host name".into()));
    }
    if known(route, key)? {
        return Ok(());
    }
    let path = route.trust_file.as_deref().ok_or_else(|| {
        SshProblem::Failed(
            "SSH doesn't use your default known_hosts file. Check the key in a terminal.".into(),
        )
    })?;
    let failed = |error: io::Error| {
        SshProblem::Failed(format!(
            "Can't save the host key in {}: {error}",
            path.display()
        ))
    };
    let directory = path
        .parent()
        .ok_or_else(|| failed(io::ErrorKind::InvalidInput.into()))?;
    check_path(directory, Kind::Directory).map_err(failed)?;
    check_path(path, Kind::File).map_err(failed)?;
    if trust.is_none() {
        return Err(SshProblem::Trust(offer));
    }

    let mut file = open(directory, path).map_err(failed)?;
    // Other aliases and processes may be adding this same host. Recheck
    // all the files under the append lock, including revocations.
    if !known(route, key)? {
        let name = if route.hash_known_hosts {
            hashed_name(&offer.name).map_err(failed)?
        } else {
            offer.name
        };
        append(&mut file.0, &name, key).map_err(failed)?;
    }
    Ok(())
}

/// An unknown *algorithm* isn't a new host. Even a revoked listing for
/// another key counts here, unlike unrelated keys in `RevokedHostKeys`.
fn known(route: &Resolved, key: &PublicKey) -> Result<bool, SshProblem> {
    let keys = read_listings(route, super::Reading::BeforeWrite).map_err(SshProblem::Failed)?;
    match verdict(&keys, key) {
        Verdict::Known => Ok(true),
        Verdict::Unknown
            if !keys
                .iter()
                .any(|entry| route.known_hosts.contains(&entry.file)) =>
        {
            Ok(false)
        }
        Verdict::Unknown | Verdict::Changed { .. } => Err(SshProblem::Changed),
        other => Err(SshProblem::Failed(
            other
                .refusal(&route.hostname, &lookup_name(route))
                .expect("not a known key"),
        )),
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Directory,
    File,
}

fn check_path(path: &Path, kind: Kind) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let directory = matches!(kind, Kind::Directory);
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err(io::Error::other("not a regular path"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if !directory && metadata.nlink() != 1 {
            return Err(io::Error::other("multiple hard links"));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("redirected path"));
        }
    }
    Ok(())
}

fn open(directory: &Path, path: &Path) -> io::Result<Locked> {
    #[cfg(unix)]
    let mut dir = fs::DirBuilder::new();
    #[cfg(not(unix))]
    let dir = fs::DirBuilder::new();
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        dir.mode(0o700);
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    match dir.create(directory) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => check_path(directory, Kind::Directory)?,
    }
    let file = options.create(true).read(true).append(true).open(path)?;
    #[cfg(unix)]
    file.try_lock()?;
    let file = Locked(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = file.0.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(io::Error::other("unsafe known_hosts file"));
        }
    }
    Ok(file)
}

/// The open `known_hosts`, which no other Rho UI writes meanwhile.
struct Locked(File);

/// Closing alone would leave the lock to a child this process is just
/// starting, which shares the open file until it runs its own program.
#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// OpenSSH's `|1|` host record: a fresh digest-sized salt per entry.
fn hashed_name(name: &str) -> io::Result<String> {
    use base64::Engine as _;
    use ring::{
        hmac,
        rand::{SecureRandom as _, SystemRandom},
    };
    let algorithm = hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY;
    let mut salt = vec![0; algorithm.digest_algorithm().output_len()];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| io::Error::other("couldn't generate a salt"))?;
    let tag = hmac::sign(&hmac::Key::new(algorithm, &salt), name.as_bytes());
    let engine = base64::engine::general_purpose::STANDARD;
    Ok(format!(
        "|1|{}|{}",
        engine.encode(salt),
        engine.encode(tag.as_ref())
    ))
}

fn append(file: &mut File, name: &str, key: &PublicKey) -> io::Result<()> {
    let mut last = *b"\n";
    if file.metadata()?.len() != 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let separator = if last == *b"\n" { "" } else { "\n" };
    let public = key.to_openssh().map_err(io::Error::other)?;
    file.write_all(format!("{separator}{name} {public}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use russh::keys::{Algorithm, EcdsaCurve};

    use super::*;
    use crate::ssh::{
        config::{AgentKeys, IdentityAgent},
        host_key::tests::{key, line},
    };

    /// A pre-filled approval can't turn a pattern into a host record or
    /// bypass a listing in another file, even if its algorithm is unsupported.
    #[test]
    fn consent_requires_one_literal_name_and_no_other_listing() {
        let home = tempfile::tempdir().expect("a temporary home");
        let path = home.path().join(".ssh/known_hosts");
        let system = home.path().join("system");
        let mut route = Resolved {
            hostname: "box".into(),
            port: 22,
            user: "tester".into(),
            identity_files: vec![],
            certificate_files: vec![],
            skipped: vec![],
            agent_keys: AgentKeys::Configured,
            identity_agent: IdentityAgent::Off,
            known_hosts: vec![path.clone(), system.clone()],
            trust_file: Some(path.clone()),
            hash_known_hosts: false,
            host_key_alias: None,
            revoked_host_keys: vec![],
        };
        let offered = key(Algorithm::Ed25519);
        let approval = |name: &str| HostKeyOffer {
            name: name.into(),
            fingerprint: offered.fingerprint(HashAlg::Sha256).to_string(),
        };
        for name in [
            "*", "a,b", "!box", "a?", "a b", "a\nb", "#box", "|1|a|b", "@revoked",
        ] {
            route.host_key_alias = Some(name.into());
            assert!(matches!(
                verify(&route, &offered, Some(&approval(name))),
                Err(SshProblem::Failed(_))
            ));
        }
        route.host_key_alias = None;
        let other = key(Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        });
        for listing in [line("b*", &other), "box ssh-unknown AAAA".to_owned()] {
            fs::write(&system, listing).expect("system file");
            assert!(matches!(
                verify(&route, &offered, None),
                Err(SshProblem::Changed | SshProblem::Failed(_))
            ));
        }
        assert!(!path.exists());
        fs::write(&system, "# no entries").expect("system file");
        verify(&route, &offered, Some(&approval("box"))).expect("create the user file");
        assert_eq!(
            fs::read_to_string(&path).expect("saved"),
            format!("{}\n", line("box", &offered))
        );
        route.hostname = "private.example".into();
        route.hash_known_hosts = true;
        verify(&route, &offered, Some(&approval("private.example"))).expect("hash the name");
        assert!(!fs::read_to_string(&path)
            .expect("saved")
            .contains("private.example"));
        let listed = super::super::read(&route).expect("ordinary verifier");
        assert_eq!(verdict(&listed, &offered), Verdict::Known);
    }

    /// A child that is just starting still has the file open after we close
    /// it. The next key must save all the same.
    #[cfg(unix)]
    #[test]
    fn the_lock_ends_with_ours_while_another_copy_is_open() {
        let home = tempfile::tempdir().expect("a temporary home");
        let directory = home.path().join(".ssh");
        let path = directory.join("known_hosts");
        let ours = open(&directory, &path).expect("the first lock");
        let _child = ours.0.try_clone().expect("a copy of the open file");
        let second = open(&directory, &path).map(drop);
        assert_eq!(
            second.map_err(|error| error.kind()),
            Err(io::ErrorKind::WouldBlock)
        );
        drop(ours);
        open(&directory, &path).expect("the lock ended with ours");
    }
}
