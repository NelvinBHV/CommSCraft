//! The members of distribution groups kept on disk: the last answer of the address book web
//! service (MS-DLX ExpandDistributionList) per account and group, so that an expanded group
//! shows its members at once while the current list is asked for (the owner observed that the
//! Windows client shows them at once as well – an observation, not documented behaviour).
//!
//! Stored under the cache directory (`$XDG_CACHE_HOME/CommSCraft/distribution-lists/<account>/`,
//! directories 0700, files 0600, never through a symbolic link); bounded in size and count.

use std::path::{Path, PathBuf};

/// The largest answer kept or read (design: a group of a few thousand members).
pub const MAX_ANSWER: u64 = 4 * 1024 * 1024;
/// Most groups kept per account (design); the oldest go first.
pub const MAX_GROUPS: usize = 200;

/// The cache directory of CommSCraft (`$XDG_CACHE_HOME/CommSCraft`).
fn root() -> Option<PathBuf> {
    crate::xdg::dir(crate::xdg::Kind::Cache)
}

fn dir(root: &Path, account: &str) -> Option<PathBuf> {
    let account = account.trim_start_matches("sip:").to_ascii_lowercase();
    if !account.contains('@') {
        return None;
    }
    let name = crate::photos::cache_name(&account)?;
    Some(root.join("distribution-lists").join(name))
}

fn file(root: &Path, account: &str, group: &str) -> Option<PathBuf> {
    let group = group.trim().to_ascii_lowercase();
    if group.is_empty() {
        return None;
    }
    Some(dir(root, account)?.join(format!("{}.xml", crate::photos::cache_name(&group)?)))
}

/// The kept answer for `group`, if any (a regular file of at most [`MAX_ANSWER`] octets).
pub fn load(account: &str, group: &str) -> Option<String> {
    load_in(&root()?, account, group)
}

fn load_in(root: &Path, account: &str, group: &str) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let path = file(root, account, group)?;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_ANSWER {
        return None;
    }
    let mut text = String::new();
    f.take(MAX_ANSWER + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_ANSWER).then_some(text)
}

/// Keeps the answer for `group`; at most [`MAX_GROUPS`] groups per account (the oldest are
/// removed). Errors are ignored: the cache only saves time.
pub fn store(account: &str, group: &str, answer: &str) {
    if let Some(root) = root() {
        store_in(&root, account, group, answer);
    }
}

fn store_in(root: &Path, account: &str, group: &str, answer: &str) {
    if answer.len() as u64 > MAX_ANSWER {
        return;
    }
    let (Some(dir), Some(path)) = (dir(root, account), file(root, account, group)) else {
        return;
    };
    if crate::setup::private_dir(&dir).is_err() {
        return;
    }
    let _ = crate::setup::replace_private(&path, answer.as_bytes());
    prune(&dir);
}

fn prune(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .take(MAX_GROUPS * 4)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".xml"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            if !m.is_file() {
                return None;
            }
            Some((m.modified().ok()?, e.path()))
        })
        .collect();
    if files.len() <= MAX_GROUPS {
        return;
    }
    files.sort();
    let extra = files.len() - MAX_GROUPS;
    for (_, p) in files.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One file per account and group (case does not matter), private, read back as written;
    /// a symbolic link in place of the file is not followed.
    #[test]
    fn answers_are_kept_per_account_and_group() {
        let base = std::env::temp_dir().join(format!("commscraft-dl-{}", std::process::id()));
        store_in(
            &base,
            "sip:Mara@Beispiel.invalid",
            "VL Mitte@beispiel.invalid",
            "<a/>",
        );
        assert_eq!(
            load_in(
                &base,
                "sip:mara@beispiel.invalid",
                "vl mitte@Beispiel.invalid"
            )
            .as_deref(),
            Some("<a/>")
        );
        assert_eq!(
            load_in(
                &base,
                "sip:other@beispiel.invalid",
                "vl mitte@beispiel.invalid"
            ),
            None
        );
        let path = file(
            &base,
            "sip:mara@beispiel.invalid",
            "vl mitte@beispiel.invalid",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", &path).unwrap();
        assert_eq!(
            load_in(
                &base,
                "sip:mara@beispiel.invalid",
                "vl mitte@beispiel.invalid"
            ),
            None
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
