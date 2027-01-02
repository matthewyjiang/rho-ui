//! The rules a machine's paths follow ([`PathStyle`]), and a path typed for
//! one ([`Typed`]): this machine's own, or as its daemon says across a link.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use typed_path::{TypedComponent, TypedPath, UnixComponent, WindowsComponent, WindowsPath};

use crate::{platform, HostPathStyle};

/// The rules a machine's paths follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStyle {
    /// This machine's, as `std::path` has them: on Windows, `\` or `/`
    /// between names, and absolute from a drive's root.
    Native,
    /// `/` between names, absolute from `/`.
    Posix,
    /// `\` or `/` between names, and absolute from a drive or a share.
    Windows,
}

impl PathStyle {
    /// The rules of a machine whose daemon says its paths are `paths`.
    pub fn remote(paths: HostPathStyle) -> Self {
        match paths {
            HostPathStyle::Windows => Self::Windows,
            _ => Self::Posix,
        }
    }

    /// The rules the absolute `path` follows: only a Windows one starts at a
    /// drive or a share.
    pub fn of(path: &Path) -> Self {
        if WindowsPath::new(path.as_os_str().as_encoded_bytes()).is_absolute() {
            Self::Windows
        } else {
            Self::Native
        }
    }

    fn is_separator(self, c: char) -> bool {
        match self {
            Self::Native => std::path::is_separator(c),
            Self::Posix => c == '/',
            Self::Windows => matches!(c, '/' | '\\'),
        }
    }

    fn is_absolute(self, text: &str) -> bool {
        match self {
            Self::Native => Path::new(text).is_absolute(),
            Self::Posix => text.starts_with('/'),
            Self::Windows => WindowsPath::new(text).is_absolute(),
        }
    }

    /// `name`, which may hold separators, in `folder`.
    pub fn join(self, folder: &Path, name: &OsStr) -> PathBuf {
        match self {
            Self::Native => folder.join(name),
            Self::Windows | Self::Posix => {
                let mut path = folder.as_os_str().to_owned();
                let sep = if self == Self::Windows { "\\" } else { "/" };
                if !path.as_encoded_bytes().ends_with(sep.as_bytes()) {
                    path.push(sep);
                }
                path.push(name);
                path.into()
            }
        }
    }

    /// Remove redundant separators and dots, preserving `..` for the daemon
    /// to resolve through symlinks.
    fn tidy(self, path: &Path) -> PathBuf {
        let bytes = path.as_os_str().as_encoded_bytes();
        let (path, sep) = match self {
            Self::Native => return path.components().collect(),
            Self::Windows => (TypedPath::windows(bytes), b'\\'),
            Self::Posix => (TypedPath::unix(bytes), b'/'),
        };
        let mut tidy = Vec::with_capacity(bytes.len());
        for part in path.components() {
            if matches!(
                part,
                TypedComponent::Windows(WindowsComponent::RootDir)
                    | TypedComponent::Unix(UnixComponent::RootDir)
            ) {
                tidy.push(sep);
            } else {
                if !tidy.is_empty() && tidy.last() != Some(&sep) {
                    tidy.push(sep);
                }
                tidy.extend(part.as_bytes());
            }
        }
        platform::path_from_bytes(&tidy)
    }

    /// The folder `path` is in, and its last name; `None` at a root, or
    /// after a last `..`, which names a folder but not by its name (as
    /// `std::path`'s `file_name` has it), so the path is browsed itself.
    fn split(self, path: &Path) -> Option<(PathBuf, OsString)> {
        let bytes = path.as_os_str().as_encoded_bytes();
        let path = match self {
            Self::Native => {
                return Some((path.parent()?.to_path_buf(), path.file_name()?.to_owned()))
            }
            Self::Windows => TypedPath::windows(bytes),
            Self::Posix => TypedPath::unix(bytes),
        };
        Some((
            platform::path_from_bytes(path.parent()?.as_bytes()),
            platform::path_from_bytes(path.file_name()?).into_os_string(),
        ))
    }

    /// Whether `path` is `root` or one of its descendants.
    pub fn under(self, path: &Path, root: &Path) -> bool {
        let bytes = path.as_os_str().as_encoded_bytes();
        let prefix = root.as_os_str().as_encoded_bytes();
        match self {
            Self::Native => path.starts_with(root),
            Self::Posix => TypedPath::unix(bytes).starts_with(prefix),
            Self::Windows => TypedPath::windows(bytes).starts_with(prefix),
        }
    }

    /// What `path` adds to `root`, if it is `root` or one of its descendants.
    fn below(self, path: &Path, root: &Path) -> Option<PathBuf> {
        let bytes = path.as_os_str().as_encoded_bytes();
        let prefix = root.as_os_str().as_encoded_bytes();
        let path = match self {
            Self::Native => return path.strip_prefix(root).ok().map(Path::to_path_buf),
            Self::Posix => TypedPath::unix(bytes),
            Self::Windows => TypedPath::windows(bytes),
        };
        let rest = path.strip_prefix(prefix).ok()?;
        Some(platform::path_from_bytes(rest.as_bytes()))
    }

    /// The folder `path` is in; `None` at a root.
    pub fn parent(self, path: &Path) -> Option<PathBuf> {
        self.split(path).map(|(parent, _)| parent)
    }

    /// The last name in `path`, or all of it at a root.
    pub fn name(self, path: &Path) -> String {
        self.split(path)
            .map_or_else(|| path.to_owned().into(), |(_, name)| name)
            .to_string_lossy()
            .into_owned()
    }

    /// `text` split after its last separator, where a path bar takes what
    /// comes before as folders to go to and what follows as a name still
    /// being typed; `None` without a separator.
    pub fn split_typed(self, text: &str) -> Option<(&str, &str)> {
        let at = text.rfind(|c: char| self.is_separator(c))?;
        // A separator is one byte in either style.
        Some(text.split_at(at + 1))
    }

    /// The folder `text` names from `from`: itself when absolute, under
    /// `home` after `~` and a separator, else under `from`. `.` and `..`
    /// go by name, not through symlinks, as a file chooser's path bar takes
    /// them, and `..` stops at the root. `None` for `~` with no home.
    pub fn resolve(self, from: &Path, home: Option<&Path>, text: &str) -> Option<PathBuf> {
        let under_home = text
            .strip_prefix('~')
            .filter(|rest| rest.is_empty() || rest.starts_with(|c: char| self.is_separator(c)));
        let (base, tail) = match under_home {
            Some(rest) => (home?, rest.trim_start_matches(|c| self.is_separator(c))),
            None => (from, text),
        };
        let bytes = base.as_os_str().as_encoded_bytes();
        let base = match self {
            Self::Native => return Some(platform::lexical_path(&base.join(tail))),
            Self::Windows => TypedPath::windows(bytes),
            Self::Posix => TypedPath::unix(bytes),
        };
        Some(platform::path_from_bytes(
            base.join(tail).normalize().as_bytes(),
        ))
    }

    /// The folders from the top of `path` down to it, each with the name a
    /// path bar shows: `home` as `~`, with nothing above it, and a root as
    /// itself.
    pub fn crumbs(self, path: &Path, home: Option<&Path>) -> Vec<(String, PathBuf)> {
        let mut crumbs = Vec::new();
        let mut at = path.to_path_buf();
        loop {
            if home == Some(at.as_path()) {
                crumbs.push(("~".to_owned(), at));
                break;
            }
            let Some((parent, name)) = self.split(&at) else {
                crumbs.push((at.display().to_string(), at));
                break;
            };
            crumbs.push((name.to_string_lossy().into_owned(), at));
            at = parent;
        }
        crumbs.reverse();
        crumbs
    }
}

/// `path` with a leading `home` written as `~`, as a shell shows it, and
/// `~` joined to the rest with the separator `path` uses there: `~\.rho` on
/// Windows, `~/.rho` for a Unix machine's. A Windows verbatim path, which
/// rho's daemon gives for a few, shows without its `\\?\` where it names the
/// same file without.
pub fn tilde(path: &Path, home: Option<&Path>) -> String {
    let path = dunce::simplified(path);
    let home = home.map(dunce::simplified);
    let Some((home, rest)) =
        home.and_then(|home| Some((home, PathStyle::of(home).below(path, home)?)))
    else {
        return path.display().to_string();
    };
    if rest.as_os_str().is_empty() {
        return "~".to_owned();
    }
    // The first separator from home's last character on: the one home
    // ends with, else the one after it.
    let from = home.as_os_str().len().saturating_sub(1);
    let bytes = path.as_os_str().as_encoded_bytes().iter().skip(from);
    let separator = bytes
        .copied()
        .find(|byte| matches!(byte, b'/' | b'\\'))
        .map_or(std::path::MAIN_SEPARATOR, char::from);
    format!("~{separator}{}", rest.display())
}

/// A path typed in project search or in added directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typed {
    /// The folder the path names.
    pub path: PathBuf,
}

impl Typed {
    /// The path `text` names on a machine whose paths follow `style`, if
    /// it is one: absolute, `~`, or under `~` and a separator (`~/`, and
    /// on Windows `~\` too), with `home` as the machine's home
    /// directory.
    pub fn parse(text: &str, home: Option<&Path>, style: PathStyle) -> Option<Self> {
        let under_home = text
            .strip_prefix('~')
            .and_then(|rest| rest.strip_prefix(|c: char| style.is_separator(c)));
        let path = if text == "~" {
            home?.to_path_buf()
        } else if let Some(rest) = under_home {
            style.join(home?, OsStr::new(rest))
        } else if style.is_absolute(text) {
            PathBuf::from(text)
        } else {
            return None;
        };
        Some(Self {
            path: style.tidy(&path),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Home shows as `~` with the separator its machine uses, whatever this
    /// one does.
    #[test]
    fn home_shows_as_tilde() {
        let (unix, windows) = ("/home/me", r"C:\Users\me");
        for (path, home, shown) in [
            ("/home/me/code/rho", unix, "~/code/rho"),
            (unix, unix, "~"),
            ("/home/meg", unix, "/home/meg"),
            (
                r"C:\Users\me\.rho\config.toml",
                windows,
                r"~\.rho\config.toml",
            ),
            (windows, windows, "~"),
            (r"C:\Users\José\.rho", r"C:\Users\José", r"~\.rho"),
            (r"C:\Users\meg", windows, r"C:\Users\meg"),
        ] {
            assert_eq!(tilde(Path::new(path), Some(Path::new(home))), shown);
        }
        assert_eq!(tilde(Path::new("/srv/x"), None), "/srv/x");
    }

    /// The verbatim path rho's daemon gives for the user's hooks file.
    #[cfg(windows)]
    #[test]
    fn a_verbatim_path_shows_without_its_prefix() {
        let home = Path::new(r"C:\Users\me");
        for (path, shown) in [
            (r"\\?\C:\Users\me\.rho\hooks.toml", r"~\.rho\hooks.toml"),
            (r"\\?\C:\Users\me", "~"),
            (r"\\?\D:\code\rho", r"D:\code\rho"),
        ] {
            assert_eq!(tilde(Path::new(path), Some(home)), shown, "{path}");
        }
    }

    /// Even on a different OS a path follows the chosen machine's rules.
    #[test]
    fn a_typed_path_follows_the_machine() {
        type Case = (&'static str, Option<&'static str>);
        let check = |cases: &[Case], home: &str, style| {
            for &(text, want) in cases {
                let got = Typed::parse(text, Some(Path::new(home)), style).map(|typed| typed.path);
                assert_eq!(got.as_deref(), want.map(Path::new), "{text:?} as {style:?}");
            }
        };
        let remote: &[Case] = &[
            ("~/co", Some("/home/me/co")),
            ("~/code/", Some("/home/me/code")),
            ("~", Some("/home/me")),
            ("/srv/x", Some("/srv/x")),
            ("/srv//x/./", Some("/srv/x")),
            // A last `..` browses the folder it names, as `std::path` has it.
            ("/srv/app/..", Some("/srv/app/..")),
            ("/", Some("/")),
            ("rho-ui", None),
            (r"C:\code", None),
            (r"~\x", None),
        ];
        check(remote, "/home/me", PathStyle::Posix);
        let (windows_home, windows): (&str, &[Case]) = (
            r"C:\Users\me",
            &[
                (r"C:\code\", Some(r"C:\code")),
                (r"\\server\share\repo", Some(r"\\server\share\repo")),
                (r"\\?\C:\code", Some(r"\\?\C:\code")),
                ("C:/code", Some(r"C:\code")),
                (r"C:\code\..", Some(r"C:\code\..")),
                (r"~\x", Some(r"C:\Users\me\x")),
                ("~/x", Some(r"C:\Users\me\x")),
                ("/srv/x", None),
                ("rho-ui", None),
            ],
        );
        check(
            windows,
            windows_home,
            PathStyle::remote(HostPathStyle::Windows),
        );
        #[cfg(windows)]
        let (home, here) = (windows_home, windows);
        #[cfg(not(windows))]
        let (home, here): (&str, &[Case]) = (
            "/home/me",
            &[
                ("~/co", Some("/home/me/co")),
                ("/srv/app/..", Some("/srv/app/..")),
                ("/", Some("/")),
                (r"C:\code", None),
                (r"~\x", None),
            ],
        );
        check(here, home, PathStyle::Native);
        assert_eq!(
            Typed::parse("~/code", None, PathStyle::Posix),
            None,
            "no home, no ~"
        );
    }

    /// A path bar takes typed folders from the folder shown, from `~` or
    /// from the root, by name, with `..` stopping at the root; and shows a
    /// folder's crumbs from `~` when under home, else from the root. A
    /// remote machine's POSIX rules hold on any host.
    #[test]
    fn a_path_bar_resolves_typed_folders_by_name() {
        type Case = (&'static str, Option<&'static str>);
        let check = |cases: &[Case], from: &str, home: &str, style: PathStyle| {
            for &(text, want) in cases {
                let got = style.resolve(Path::new(from), Some(Path::new(home)), text);
                assert_eq!(got, want.map(PathBuf::from), "{text:?} as {style:?}");
            }
        };
        let remote: &[Case] = &[
            ("src/", Some("/srv/app/src")),
            ("src//lib/./", Some("/srv/app/src/lib")),
            ("../", Some("/srv")),
            ("../../../../", Some("/")),
            ("/etc/", Some("/etc")),
            ("~/", Some("/home/me")),
            ("~/code/../x/", Some("/home/me/x")),
            (r"C:\x\", Some(r"/srv/app/C:\x\")),
        ];
        check(remote, "/srv/app", "/home/me", PathStyle::Posix);
        assert_eq!(
            PathStyle::Posix.resolve(Path::new("/"), None, "~/"),
            None,
            "no home, no ~"
        );
        #[cfg(not(windows))]
        check(
            &[("../b/", Some("/srv/b")), ("~/", Some("/home/me"))],
            "/srv/app",
            "/home/me",
            PathStyle::Native,
        );
        check(
            &[
                (r"..\b\", Some(r"C:\srv\b")),
                ("D:/x/", Some(r"D:\x")),
                (r"~\", Some(r"C:\Users\me")),
                (r"..\..\..\", Some(r"C:\")),
            ],
            r"C:\srv\app",
            r"C:\Users\me",
            PathStyle::Windows,
        );

        let crumbs = |path: &str, home: &str| -> Vec<String> {
            PathStyle::Posix
                .crumbs(Path::new(path), Some(Path::new(home)))
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        assert_eq!(
            crumbs("/home/me/code/app", "/home/me"),
            ["~", "code", "app"]
        );
        assert_eq!(crumbs("/srv/app", "/home/me"), ["/", "srv", "app"]);
        assert_eq!(crumbs("/", "/home/me"), ["/"]);
        assert_eq!(
            PathStyle::Posix.split_typed("~/code/ap"),
            Some(("~/code/", "ap")),
        );
    }
}
