pub(crate) mod keep;
pub(crate) mod keychain;
mod model;

use model::SavedMachine;
pub(crate) use model::{Receipt, fingerprint};
use objc2_foundation::{NSHomeDirectory, NSNumber, NSString, NSURL, NSURLIsExcludedFromBackupKey};
use std::path::{Path, PathBuf};

pub(crate) fn machines_path() -> PathBuf {
    PathBuf::from(NSHomeDirectory().to_string()).join("Library/Application Support/machines.json")
}

pub(crate) fn exclude_from_backup(directory: &Path) -> Result<(), keep::KeepError> {
    let path = NSString::from_str(directory.to_str().ok_or(keep::KeepError)?);
    let url = NSURL::fileURLWithPath_isDirectory(&path, true);
    // NSURLIsExcludedFromBackupKey takes a boolean NSNumber.
    unsafe {
        url.setResourceValue_forKey_error(
            Some(&NSNumber::numberWithBool(true)),
            NSURLIsExcludedFromBackupKey,
        )
    }
    .map_err(|_| keep::KeepError)
}
