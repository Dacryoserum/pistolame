//! Albums filed as another disc of another album: a bonus edition tagged as its own album
//! shows inside the main one, under its own disc. Only the library records it; the music files
//! are never modified.

use std::collections::{HashMap, HashSet};

use pistolame_library::{AlbumKey, AlbumMerge, MusicFile};

/// The stored merges that can apply to `tracks`: the source and the target both hold tracks,
/// differ, and the target is not itself attached elsewhere (no chains, no cycles). The others
/// stay stored, and apply again if the target's files come back.
pub(crate) fn applicable_merges(
    tracks: &[MusicFile],
    merges: &HashMap<AlbumKey, AlbumMerge>,
) -> HashMap<AlbumKey, AlbumMerge> {
    if merges.is_empty() {
        return HashMap::new();
    }
    let present: HashSet<AlbumKey> = tracks.iter().map(AlbumKey::of).collect();
    merges
        .iter()
        .filter(|(source, merge)| {
            *source != &merge.target
                && present.contains(*source)
                && present.contains(&merge.target)
                && !merges.contains_key(&merge.target)
        })
        .map(|(source, merge)| (source.clone(), merge.clone()))
        .collect()
}

/// The disc an album attached to an album holding `tracks` shows under: the one after its last
/// disc (an untagged disc counts as disc 1).
pub(crate) fn next_disc_number(tracks: &[MusicFile]) -> u64 {
    tracks
        .iter()
        .map(|track| track.disc_number.max(1))
        .max()
        .unwrap_or(0)
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn track(directory: &str, album: &str, disc_number: u64) -> MusicFile {
        MusicFile {
            path: PathBuf::from(directory).join("01.flac"),
            title: "01".into(),
            album: album.into(),
            artist: String::new(),
            disc_number,
            track_number: 1,
            sample_rate_hz: 44_100,
            bits_per_sample: 16,
            codec: "FLAC".into(),
            is_lossy: false,
            duration_seconds: 1,
            year: None,
            sort_album: None,
            sort_album_artist: None,
            genre: None,
            added_seconds: 0,
            play_count: 0,
            last_played_seconds: None,
            artwork: None,
        }
    }

    fn key(directory: &str, album: &str) -> AlbumKey {
        AlbumKey {
            directory: directory.into(),
            title: album.into(),
        }
    }

    fn merge_into(directory: &str, album: &str) -> AlbumMerge {
        AlbumMerge {
            target: key(directory, album),
            disc_number: 2,
        }
    }

    #[test]
    fn a_merge_applies_only_when_both_albums_are_present() {
        let tracks = vec![track("/m/a", "A", 1), track("/m/b", "A (Bonus)", 1)];
        let merges = HashMap::from([
            (key("/m/b", "A (Bonus)"), merge_into("/m/a", "A")),
            (key("/m/gone", "Gone"), merge_into("/m/a", "A")),
            (key("/m/b", "A (Bonus)2"), merge_into("/m/gone", "Gone")),
        ]);
        let applicable = applicable_merges(&tracks, &merges);
        assert_eq!(applicable.len(), 1);
        assert!(applicable.contains_key(&key("/m/b", "A (Bonus)")));
    }

    #[test]
    fn chained_or_self_merges_never_apply() {
        let tracks = vec![
            track("/m/a", "A", 1),
            track("/m/b", "B", 1),
            track("/m/c", "C", 1),
        ];
        let merges = HashMap::from([
            (key("/m/a", "A"), merge_into("/m/b", "B")),
            (key("/m/b", "B"), merge_into("/m/a", "A")),
            (key("/m/c", "C"), merge_into("/m/c", "C")),
        ]);
        assert!(applicable_merges(&tracks, &merges).is_empty());
    }

    #[test]
    fn the_attached_disc_follows_the_last_one() {
        assert_eq!(next_disc_number(&[track("/m", "A", 0)]), 2);
        assert_eq!(
            next_disc_number(&[track("/m", "A", 1), track("/m", "A", 2)]),
            3
        );
        assert_eq!(next_disc_number(&[]), 1);
    }
}
