//! "Modifier l'album" › "Rattacher à un album": shows this album inside another one as its next
//! disc (a bonus edition tagged as its own album), or detaches the albums attached to it. Stored
//! in the library; the music files are never modified.

use super::*;

/// More rows than a quick scan reads; typing narrows the list.
const MAXIMUM_ATTACH_CANDIDATES: usize = 50;

impl UiBridge {
    /// Fills the attach section of the sheet for the album the draft edits.
    pub(super) fn begin_album_attach(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        state.set_editor_attach_query("".into());
        // An album holding attached discs stays a target: attaching it too would chain.
        let can_attach = self
            .album_edit
            .borrow()
            .as_ref()
            .and_then(|draft| {
                self.albums
                    .borrow()
                    .get(draft.index)
                    .map(|album| album.attached.is_empty())
            })
            .unwrap_or(false);
        state.set_editor_can_attach(can_attach);
        self.show_attached_albums();
        self.show_attach_candidates();
    }

    /// Lists the albums that may receive this one: those sharing an artist with it, or those
    /// matching the typed text.
    pub(super) fn show_attach_candidates(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        let query_words = crate::search::query_words(state.get_editor_attach_query().as_str());
        let mut draft = self.album_edit.borrow_mut();
        let Some(draft) = draft.as_mut() else {
            return;
        };
        let albums = self.albums.borrow();
        let Some(edited) = albums.get(draft.index) else {
            return;
        };
        let edited_artists: Vec<String> = edited
            .artists
            .iter()
            .map(|artist| crate::search::normalize(artist))
            .collect();
        let is_candidate = |album: &Album| {
            if query_words.is_empty() {
                album
                    .artists
                    .iter()
                    .any(|artist| edited_artists.contains(&crate::search::normalize(artist)))
            } else {
                crate::search::matches(&query_words, &[&album.title, &album.artist])
            }
        };
        draft.attach_candidates = albums
            .iter()
            .enumerate()
            .filter(|(index, album)| *index != draft.index && is_candidate(album))
            .map(|(index, _)| index)
            .take(MAXIMUM_ATTACH_CANDIDATES)
            .collect();
        let labels: Vec<SharedString> = draft
            .attach_candidates
            .iter()
            .filter_map(|index| albums.get(*index))
            .map(|album| format!("{} · {}", album.title, album.artist).into())
            .collect();
        let selected_row = draft
            .attach_to
            .as_ref()
            .and_then(|target| {
                draft
                    .attach_candidates
                    .iter()
                    .position(|index| albums.get(*index).is_some_and(|album| album.key == *target))
            })
            .map_or(-1, |row| row as i32);
        state.set_editor_attach_candidates(ModelRc::new(VecModel::from(labels)));
        state.set_editor_attach_target(selected_row);
    }

    /// Selects candidate `row` as the album to show this one in; a second click clears it.
    pub(super) fn editor_choose_attach_target(&self, row: usize) {
        {
            let mut draft = self.album_edit.borrow_mut();
            let Some(draft) = draft.as_mut() else {
                return;
            };
            let Some(key) = draft.attach_candidates.get(row).and_then(|index| {
                self.albums
                    .borrow()
                    .get(*index)
                    .map(|album| album.key.clone())
            }) else {
                return;
            };
            draft.attach_to = if draft.attach_to.as_ref() == Some(&key) {
                None
            } else {
                Some(key)
            };
        }
        self.show_attach_candidates();
    }

    /// Marks attached album `row` (as listed) to show on its own again once saved.
    pub(super) fn editor_detach(&self, row: usize) {
        {
            let mut draft = self.album_edit.borrow_mut();
            let Some(draft) = draft.as_mut() else {
                return;
            };
            let albums = self.albums.borrow();
            let Some(key) = albums
                .get(draft.index)
                .map(|album| still_attached(album, &draft.detached))
                .and_then(|attached| attached.get(row).map(|attached| attached.key.clone()))
            else {
                return;
            };
            draft.detached.push(key);
        }
        self.show_attached_albums();
    }

    fn show_attached_albums(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let draft = self.album_edit.borrow();
        let Some(draft) = draft.as_ref() else {
            return;
        };
        let labels: Vec<SharedString> = self
            .albums
            .borrow()
            .get(draft.index)
            .map(|album| still_attached(album, &draft.detached))
            .unwrap_or_default()
            .iter()
            .map(|attached| {
                format!("Disque {} · {}", attached.disc_number, attached.key.title).into()
            })
            .collect();
        window
            .global::<AppState>()
            .set_editor_attached(ModelRc::new(VecModel::from(labels)));
    }

    /// Writes the draft's attach and detach choices, then rebuilds the catalog and, after an
    /// attach, opens the album that now holds this one.
    pub(super) fn save_album_attachments(
        &self,
        attach_to: Option<&AlbumKey>,
        detached: &[AlbumKey],
        edited: &AlbumKey,
    ) {
        if attach_to.is_none() && detached.is_empty() {
            return;
        }
        let merge = attach_to.and_then(|target| {
            let albums = self.albums.borrow();
            let target_album = albums.iter().find(|album| album.key == *target)?;
            Some(pistolame_library::AlbumMerge {
                target: target.clone(),
                disc_number: crate::album_merging::next_disc_number(&target_album.tracks),
            })
        });
        let snapshot = self.with_library(|store| {
            for key in detached {
                store.set_album_merge(key, None)?;
            }
            if let Some(merge) = &merge {
                store.set_album_merge(edited, Some(merge))?;
            }
            store.snapshot()
        });
        let Some(snapshot) = snapshot else {
            return;
        };
        self.replace_albums(snapshot);
        if let Some(merge) = merge {
            self.navigate_to(crate::navigation::Page::AlbumDetail {
                album: merge.target,
            });
        }
    }
}

/// The albums attached to `album` that the draft has not detached.
fn still_attached(album: &Album, detached: &[AlbumKey]) -> Vec<AttachedAlbum> {
    album
        .attached
        .iter()
        .filter(|attached| !detached.contains(&attached.key))
        .cloned()
        .collect()
}
