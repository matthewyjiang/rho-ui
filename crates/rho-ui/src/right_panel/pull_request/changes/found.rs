//! What a read of the changes found, parsed, and what is said of it.

use rho_ui_core::{file_digest, LeftOutFile, LeftOutWhy, PullRequestChanges};

use crate::right_panel::diff::{lines_changed, Group, PATCH_LIMIT};

/// What a read of the changes found.
pub(super) struct Found {
    pub(super) head_oid: String,
    /// How many files the pull request changes.
    pub(super) files: u64,
    /// Those that nothing names.
    pub(super) unnamed: u64,
    pub(super) added: usize,
    pub(super) deleted: usize,
    pub(super) left_out: Vec<LeftOutFile>,
    /// Whether the patch stopped at [`PATCH_LIMIT`].
    pub(super) truncated: bool,
    /// Tells whether another patch is the same.
    pub(super) digest: String,
}

/// A read parsed, off the UI thread.
pub(super) struct Parsed {
    pub(super) found: Found,
    pub(super) group: Group,
}

impl Parsed {
    /// What `changes` show.
    ///
    /// # Errors
    ///
    /// Fails, in words for people, if the patch isn't one.
    pub(super) fn of(changes: &PullRequestChanges) -> Result<Self, String> {
        let group = Group::parse(None, std::path::PathBuf::new(), &changes.patch)?;
        // A file that turns into a link is one, though git writes it as two.
        let shown = group.files.chunk_by(|a, b| a.path() == b.path()).count();
        let named = shown + changes.left_out.len();
        let (added, deleted) = lines_changed(&group.files);
        let left_out = |lines: fn(&LeftOutFile) -> u64| {
            let lines = changes.left_out.iter().map(lines).sum::<u64>();
            usize::try_from(lines).unwrap_or(usize::MAX)
        };
        Ok(Self {
            found: Found {
                head_oid: changes.head_oid.clone(),
                files: changes.files,
                unnamed: changes
                    .files
                    .saturating_sub(u64::try_from(named).unwrap_or(u64::MAX)),
                added: added + left_out(|file| file.additions),
                deleted: deleted + left_out(|file| file.deletions),
                left_out: changes.left_out.clone(),
                truncated: changes.truncated,
                digest: file_digest(&changes.patch),
            },
            group,
        })
    }
}

impl Found {
    /// What of the changes isn't shown, and why; empty if all of it is.
    /// `site` is the forge's name, and `others` the other repositories the
    /// pull request changes.
    pub(super) fn unshown(&self, site: &str, others: &[String]) -> String {
        let limit = PATCH_LIMIT >> 20;
        let number = |files: usize| u64::try_from(files).unwrap_or(u64::MAX);
        let count = |is: fn(LeftOutWhy) -> bool| {
            let files = self.left_out.iter().filter(|file| is(file.why));
            number(files.count())
        };
        let all = number(self.left_out.len());
        let no_text = count(|why| why == LeftOutWhy::NoText);
        let no_room = count(|why| why == LeftOutWhy::Limit);
        // Who a reason is for: all of them, unless there are more reasons.
        let whom = |count: u64| match count {
            1 if all == 1 => "it".to_owned(),
            count if count == all => "them".to_owned(),
            count => grouped(count),
        };
        let reasons = [
            (
                no_text,
                format!("{site} gives no text for {}", whom(no_text)),
            ),
            (
                no_room,
                if self.truncated {
                    format!("the diff stops at {limit} MiB")
                } else {
                    format!("{site}'s answer has no room for {}", whom(no_room))
                },
            ),
            (
                all - no_text - no_room,
                "update Rho UI to see why".to_owned(),
            ),
        ];
        let reasons: Vec<String> = reasons
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(_, why)| why)
            .collect();
        let mut says = Vec::new();
        if all > 0 {
            let (count, files) = (grouped(all), grouped(self.files));
            let verb = if all == 1 { "isn't" } else { "aren't" };
            let why = reasons.join(", ");
            says.push(format!("{count} of {files} files {verb} shown: {why}."));
        }
        match self.unnamed {
            0 => {}
            1 => says.push("1 more file isn't listed.".to_owned()),
            count => says.push(format!("{} more files aren't listed.", grouped(count))),
        }
        if !others.is_empty() {
            let others = others.join(", ");
            says.push(format!("The changes to {others} aren't shown."));
        }
        says.join(" ")
    }
}

/// `count`, with commas between its thousands.
pub(in crate::right_panel::pull_request) fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut words = String::new();
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            words.push(',');
        }
        words.push(digit);
    }
    words
}
