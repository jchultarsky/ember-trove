//! Server-side commands, run inside the API container instead of serving:
//!
//! ```text
//! docker exec deploy-api-1 ember-trove-api backup create [--comment TEXT]
//! docker exec deploy-api-1 ember-trove-api data-key status
//! docker exec deploy-api-1 ember-trove-api data-key rotate
//! ```
//!
//! `data-key status` counts the stored account numbers by key (current,
//! previous, another); `data-key rotate` re-encrypts the previous key's
//! under the current one (`crate::key_rotation`, 2026-12-05). Counts
//! only, never a number.
//!
//! `backup create` makes the same backup as the admin's button
//! (`backup::create_backup`), recorded as made by
//! `common::backup::AUTOMATIC_ACTOR`, then deletes the automatic backups past
//! the newest N: the number an admin chose on Admin → Backup, or
//! `AUTOMATIC_KEPT` (2026-12-04). The release workflow runs it after each
//! deploy (2026-11-02), and the Daily Backup workflow once a day.
//!
//! There is no sign-in: running it takes a shell on the server, which can
//! already read the database and storage credentials. Nothing new listens on
//! the network, and no new credential exists.

use common::backup::{AUTOMATIC_ACTOR, BackupSettings};

use crate::{backup, key_rotation, state::AppState};

const USAGE: &str =
    "usage: ember-trove-api [backup create [--comment TEXT] | data-key status | data-key rotate]";

/// What to run instead of the server.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    BackupCreate { comment: Option<String> },
    DataKeyStatus,
    DataKeyRotate,
}

/// The command in the arguments (without the program name). `Ok(None)`
/// means no arguments: serve as usual. Anything unrecognised is an error,
/// so a typo never starts a second server.
pub fn parse(args: &[String]) -> Result<Option<Command>, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => Ok(None),
        ["backup", "create"] => Ok(Some(Command::BackupCreate { comment: None })),
        ["backup", "create", "--comment", c] if !c.trim().is_empty() => {
            Ok(Some(Command::BackupCreate {
                comment: Some(c.trim().to_string()),
            }))
        }
        ["data-key", "status"] => Ok(Some(Command::DataKeyStatus)),
        ["data-key", "rotate"] => Ok(Some(Command::DataKeyRotate)),
        _ => Err(USAGE.to_string()),
    }
}

/// Run `command` and report on stdout. Counts and ids only: no content.
pub async fn run(command: Command, state: &AppState) -> anyhow::Result<()> {
    match command {
        Command::BackupCreate { comment } => {
            let job = backup::create_backup(state, AUTOMATIC_ACTOR, comment.as_deref())
                .await
                .map_err(|e| anyhow::anyhow!("backup failed: {e}"))?;
            println!(
                "backup {} created: {} bytes, {} nodes, {} tasks, {} notes, {} attachments",
                job.id,
                job.size_bytes,
                job.node_count,
                job.task_count,
                job.note_count,
                job.attachment_count
            );
            // The admin's choice (Admin → Backup), or the default. A failed
            // read prunes nothing: guessing could delete backups an admin
            // chose to keep. The run then fails, and the owner hears of it.
            let settings = state
                .backup
                .automatic_kept()
                .await
                .map(BackupSettings::from_stored)
                .map_err(|e| anyhow::anyhow!("reading the backup settings failed: {e}"))?;
            let kept = settings.kept();
            let pruned = backup::prune_automatic(
                state.backup.as_ref(),
                state.object_store.as_ref(),
                state.object_deletions.as_ref(),
                kept,
            )
            .await
            .map_err(|e| anyhow::anyhow!("pruning old automatic backups failed: {e}"))?;
            println!("deleted {pruned} automatic backup(s) past the newest {kept}");
            Ok(())
        }
        Command::DataKeyStatus => {
            let keys = keys(state)?;
            let c = key_rotation::counts(&state.pool, keys).await?;
            println!(
                "account numbers: {} under the current key, {} under the previous key{}, {} under another key",
                c.current,
                c.previous,
                if keys.previous().is_some() {
                    ""
                } else {
                    " (none set)"
                },
                c.other
            );
            Ok(())
        }
        Command::DataKeyRotate => {
            let keys = keys(state)?;
            let r = key_rotation::rotate(&state.pool, keys).await?;
            println!(
                "re-encrypted {} account number(s) under the current key; {} changed meanwhile (run again)",
                r.rotated, r.changed
            );
            // A number the previous key can't open is kept, and the run
            // fails, so the owner hears of it before taking the key out.
            if r.unopened > 0 {
                anyhow::bail!(
                    "{} account number(s) did not open with the previous key and were kept as they are",
                    r.unopened
                );
            }
            Ok(())
        }
    }
}

fn keys(state: &AppState) -> anyhow::Result<&crate::data_key::Keyring> {
    state
        .data_key
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("{} is not set", crate::data_key::VAR))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_arguments_serves() {
        assert_eq!(parse(&[]), Ok(None));
    }

    #[test]
    fn backup_create_takes_an_optional_comment() {
        assert_eq!(
            parse(&args(&["backup", "create"])),
            Ok(Some(Command::BackupCreate { comment: None }))
        );
        assert_eq!(
            parse(&args(&[
                "backup",
                "create",
                "--comment",
                "  After v3.11.0 "
            ])),
            Ok(Some(Command::BackupCreate {
                comment: Some("After v3.11.0".into())
            }))
        );
    }

    #[test]
    fn the_data_key_commands() {
        assert_eq!(
            parse(&args(&["data-key", "status"])),
            Ok(Some(Command::DataKeyStatus))
        );
        assert_eq!(
            parse(&args(&["data-key", "rotate"])),
            Ok(Some(Command::DataKeyRotate))
        );
    }

    #[test]
    fn anything_else_is_refused_with_the_usage() {
        for bad in [
            &["backup"][..],
            &["backup", "delete"],
            &["backup", "create", "--comment"],
            &["backup", "create", "--comment", "   "],
            &["backup", "create", "extra"],
            &["serve"],
            &["--help"],
            &["data-key"],
            &["data-key", "rotate", "--force"],
            &["data-key", "show"],
        ] {
            assert_eq!(parse(&args(bad)), Err(USAGE.to_string()), "{bad:?}");
        }
    }
}
