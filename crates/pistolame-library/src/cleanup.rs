//! "Nettoyer la bibliothèque": finds the albums whose files are gone from the disk and the
//! albums held twice (identical copies in two folders). Only the library forgets them; the music
//! files are never touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::MusicFile;
use crate::store::{AlbumKey, LibraryError, LibraryStore};

/// What a cleanup would remove from the library, by album.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanupPlan {
    /// Tracks whose file no longer exists.
    pub missing_tracks: Vec<PathBuf>,
    /// How many albums hold such tracks.
    pub missing_album_count: usize,
    /// Tracks of the extra copies of an album held twice; one copy of each stays.
    pub duplicate_tracks: Vec<PathBuf>,
    /// How many extra copies those tracks make.
    pub duplicate_album_count: usize,
}

impl CleanupPlan {
    /// Whether there is nothing to remove.
    pub fn is_empty(&self) -> bool {
        self.missing_tracks.is_empty() && self.duplicate_tracks.is_empty()
    }

    /// Every track to remove.
    pub fn all_tracks(&self) -> Vec<PathBuf> {
        let mut tracks = self.missing_tracks.clone();
        tracks.extend(self.duplicate_tracks.iter().cloned());
        tracks
    }
}

impl LibraryStore {
    /// Looks at every track of the library for a cleanup (reads the disk: call it off the UI
    /// thread). Nothing is changed; [`LibraryStore::remove_tracks`] applies the plan.
    ///
    /// # Errors
    /// Fails when the database cannot be read.
    pub fn plan_cleanup(&self) -> Result<CleanupPlan, LibraryError> {
        let tracks = self.snapshot()?.tracks;
        let roots = self.roots()?;
        Ok(plan_cleanup(&tracks, &roots, |path| path.exists()))
    }
}

/// The cleanup of `tracks`, added through `roots`, where `exists` tells whether a file or folder
/// is on the disk.
///
/// A track whose file is gone counts as missing, except when its whole added folder and that
/// folder's parent are gone too: that is an unplugged drive (`E:\Music`, `/Volumes/Disk/Music`),
/// whose albums come back with it. A folder deleted from a disk still present leaves its parent.
pub fn plan_cleanup(
    tracks: &[MusicFile],
    roots: &[PathBuf],
    exists: impl Fn(&Path) -> bool,
) -> CleanupPlan {
    let mut plan = CleanupPlan::default();
    let mut albums: HashMap<AlbumKey, Vec<&MusicFile>> = HashMap::new();
    for track in tracks {
        albums.entry(AlbumKey::of(track)).or_default().push(track);
    }
    let mut present_albums: Vec<Vec<&MusicFile>> = Vec::new();
    for album_tracks in albums.into_values() {
        let missing: Vec<PathBuf> = album_tracks
            .iter()
            .filter(|track| {
                !exists(&track.path) && !is_on_unplugged_drive(&track.path, roots, &exists)
            })
            .map(|track| track.path.clone())
            .collect();
        if missing.is_empty() {
            present_albums.push(album_tracks);
        } else {
            plan.missing_album_count += 1;
            plan.missing_tracks.extend(missing);
        }
    }
    add_duplicates(present_albums, &mut plan);
    plan
}

/// Whether `path` lies under an added folder that is gone along with its parent.
fn is_on_unplugged_drive(path: &Path, roots: &[PathBuf], exists: &impl Fn(&Path) -> bool) -> bool {
    roots
        .iter()
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.components().count())
        .is_some_and(|root| !exists(root) && root.parent().is_none_or(|parent| !exists(parent)))
}

/// Among albums with the same content, keeps the most played copy (then the oldest added, then
/// the first by folder) and plans the others' removal.
fn add_duplicates(albums: Vec<Vec<&MusicFile>>, plan: &mut CleanupPlan) {
    let mut copies: HashMap<Vec<String>, Vec<Vec<&MusicFile>>> = HashMap::new();
    for album in albums {
        copies
            .entry(album_signature(&album))
            .or_default()
            .push(album);
    }
    for mut same in copies.into_values().filter(|same| same.len() > 1) {
        same.sort_by_key(|album| {
            let plays: u64 = album.iter().map(|track| u64::from(track.play_count)).sum();
            let added = album
                .iter()
                .map(|track| track.added_seconds)
                .min()
                .unwrap_or(0);
            let first_path = album.iter().map(|track| track.path.clone()).min();
            (std::cmp::Reverse(plays), added, first_path)
        });
        for extra in same.into_iter().skip(1) {
            plan.duplicate_album_count += 1;
            plan.duplicate_tracks
                .extend(extra.iter().map(|track| track.path.clone()));
        }
    }
}

/// What two copies of one album share: album, artist and, track by track, position, title,
/// duration and format. A CD rip and a hi-res download of an album differ, and both stay.
fn album_signature(album: &[&MusicFile]) -> Vec<String> {
    let mut lines: Vec<String> = album
        .iter()
        .map(|track| {
            format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
                track.album.to_lowercase(),
                track.artist.to_lowercase(),
                track.disc_number.max(1),
                track.track_number,
                track.title.to_lowercase(),
                track.duration_seconds,
                track.sample_rate_hz,
                track.bits_per_sample,
                track.codec,
            )
        })
        .collect();
    lines.sort();
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn track(path: &str, title: &str) -> MusicFile {
        let path = PathBuf::from(path);
        MusicFile {
            title: title.into(),
            album: "Album".into(),
            artist: "Artiste".into(),
            disc_number: 1,
            track_number: 1,
            sample_rate_hz: 44_100,
            bits_per_sample: 16,
            codec: "FLAC".into(),
            is_lossy: false,
            duration_seconds: 200,
            year: None,
            sort_album: None,
            sort_album_artist: None,
            genre: None,
            added_seconds: 0,
            play_count: 0,
            last_played_seconds: None,
            artwork: None,
            path,
        }
    }

    fn on_disk(paths: &[&str]) -> impl Fn(&Path) -> bool {
        let paths: HashSet<PathBuf> = paths.iter().map(PathBuf::from).collect();
        move |path: &Path| paths.contains(path)
    }

    #[test]
    fn an_album_deleted_from_the_disk_is_missing_even_as_its_own_folder() {
        let tracks = [track("/music/Album/01.flac", "Un")];
        let roots = [PathBuf::from("/music/Album")];
        let plan = plan_cleanup(&tracks, &roots, on_disk(&["/music"]));
        assert_eq!(plan.missing_album_count, 1);
        assert_eq!(
            plan.missing_tracks,
            vec![PathBuf::from("/music/Album/01.flac")]
        );
    }

    #[test]
    fn an_unplugged_drive_keeps_its_albums() {
        let tracks = [track("/Volumes/Disk/Music/Album/01.flac", "Un")];
        let roots = [PathBuf::from("/Volumes/Disk/Music")];
        let plan = plan_cleanup(&tracks, &roots, on_disk(&["/Volumes"]));
        assert!(plan.is_empty());
    }

    #[test]
    fn the_most_played_copy_stays_and_other_formats_are_not_duplicates() {
        let mut played = track("/b/Album/01.flac", "Un");
        played.play_count = 3;
        let mut hi_res = track("/c/Album/01.flac", "Un");
        hi_res.sample_rate_hz = 96_000;
        let tracks = [track("/a/Album/01.flac", "Un"), played, hi_res];
        let plan = plan_cleanup(
            &tracks,
            &[],
            on_disk(&["/a/Album/01.flac", "/b/Album/01.flac", "/c/Album/01.flac"]),
        );
        assert_eq!(plan.duplicate_album_count, 1);
        assert_eq!(
            plan.duplicate_tracks,
            vec![PathBuf::from("/a/Album/01.flac")]
        );
        assert!(plan.missing_tracks.is_empty());
    }

    #[test]
    fn albums_with_different_tracks_are_not_duplicates() {
        let tracks = [
            track("/a/Album/01.flac", "Un"),
            track("/b/Album/01.flac", "Deux"),
        ];
        let plan = plan_cleanup(
            &tracks,
            &[],
            on_disk(&["/a/Album/01.flac", "/b/Album/01.flac"]),
        );
        assert!(plan.is_empty());
    }
}
