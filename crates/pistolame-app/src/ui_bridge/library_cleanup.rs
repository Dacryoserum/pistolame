//! Réglages › Bibliothèque › "Nettoyer": forgets the albums whose files are gone from the disk
//! and the extra copies of albums held twice, on a worker thread (it reads the disk). The music
//! files are never touched, and "Annuler" brings everything back.

use super::*;
use pistolame_library::CleanupPlan;

/// What the cleanup worker sends back: the plan applied and the library after it.
pub(super) type CleanupOutcome = Result<(CleanupPlan, Option<LibrarySnapshot>), String>;

impl UiBridge {
    /// Starts a cleanup, unless one runs or an import is in progress.
    pub(super) fn clean_up_library(&self) {
        if self.library_cleanup.borrow().is_some() {
            return;
        }
        if self.is_importing.get() {
            self.message("Attendez la fin de l’import avant de nettoyer la bibliothèque.".into());
            return;
        }
        let Some(database) = self.library_database.clone() else {
            return;
        };
        let (sender, receiver) = unbounded::<CleanupOutcome>();
        let spawned = std::thread::Builder::new()
            .name("pistolame-library-cleanup".into())
            .spawn(move || {
                let _ = sender.send(clean_up(&database).map_err(|error| error.to_string()));
            });
        if let Err(error) = spawned {
            self.message(format!("Nettoyage impossible : {error}"));
            return;
        }
        *self.library_cleanup.borrow_mut() = Some(receiver);
        self.show_cleanup_running(true);
    }

    /// Shows the cleanup's result once the worker is done.
    pub(super) fn collect_library_cleanup(&self) {
        let outcome = match self
            .library_cleanup
            .borrow()
            .as_ref()
            .map(Receiver::try_recv)
        {
            None | Some(Err(crossbeam_channel::TryRecvError::Empty)) => return,
            Some(Ok(outcome)) => Ok(outcome),
            Some(Err(crossbeam_channel::TryRecvError::Disconnected)) => Err(()),
        };
        self.library_cleanup.borrow_mut().take();
        self.show_cleanup_running(false);
        match outcome {
            Ok(Ok((plan, Some(snapshot)))) => {
                self.replace_albums(snapshot);
                self.notice_with_undo(
                    cleanup_summary(&plan),
                    super::undo::UndoableChange::LibraryRemoval {
                        paths: plan.all_tracks(),
                    },
                );
            }
            Ok(Ok((_, None))) => {
                self.message("Rien à nettoyer : aucun album introuvable ni en double.".into());
            }
            Ok(Err(error)) => self.message(format!("Nettoyage impossible : {error}")),
            Err(()) => self.message("Nettoyage interrompu.".into()),
        }
    }

    fn show_cleanup_running(&self, is_running: bool) {
        if let Some(window) = self.window.upgrade() {
            window
                .global::<AppState>()
                .set_is_cleaning_library(is_running);
        }
    }
}

/// The worker side: plans, then forgets the tracks (as "Retirer de la bibliothèque" does, so
/// that "Annuler" works the same) and reads the library again. No snapshot when nothing changed.
fn clean_up(
    database: &std::path::Path,
) -> Result<(CleanupPlan, Option<LibrarySnapshot>), pistolame_library::LibraryError> {
    let mut store = LibraryStore::open(database)?;
    let plan = store.plan_cleanup()?;
    if plan.is_empty() {
        return Ok((plan, None));
    }
    store.remove_tracks(&plan.all_tracks())?;
    let snapshot = store.snapshot()?;
    Ok((plan, Some(snapshot)))
}

/// "2 albums introuvables et 1 doublon retirés de la bibliothèque".
fn cleanup_summary(plan: &CleanupPlan) -> String {
    let plural = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    let parts: Vec<String> = [
        (plan.missing_album_count > 0).then(|| {
            plural(
                plan.missing_album_count,
                "album introuvable",
                "albums introuvables",
            )
        }),
        (plan.duplicate_album_count > 0)
            .then(|| plural(plan.duplicate_album_count, "doublon", "doublons")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let total = plan.missing_album_count + plan.duplicate_album_count;
    format!(
        "{} {} de la bibliothèque",
        parts.join(" et "),
        if total == 1 { "retiré" } else { "retirés" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_each_kind_with_its_plural() {
        let plan = CleanupPlan {
            missing_album_count: 2,
            duplicate_album_count: 1,
            ..CleanupPlan::default()
        };
        assert_eq!(
            cleanup_summary(&plan),
            "2 albums introuvables et 1 doublon retirés de la bibliothèque"
        );
        let plan = CleanupPlan {
            missing_album_count: 1,
            ..CleanupPlan::default()
        };
        assert_eq!(
            cleanup_summary(&plan),
            "1 album introuvable retiré de la bibliothèque"
        );
    }
}
