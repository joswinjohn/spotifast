//! Every song in the local files folder, as Spotify's own Local Files list
//! shows them.
//!
//! No Spotify service holds that list, so nothing can load it by its URI.
//! The app plays it as the songs themselves and keeps the URI as the name of
//! where they play from.

use std::path::Path;

use crate::api::models::PlayableItem;
use crate::app::LocalFiles;

/// What Spotify's desktop app calls its Local Files list.
pub const CONTEXT_URI: &str = "spotify:internal:local-files";

/// Whether `uri` is a song in a file rather than one of Spotify's.
pub fn is_local(uri: &str) -> bool {
    uri.starts_with("spotify:local:")
}

/// The song at `uri`, described by its URI, which is all of a file's tags
/// the player reads. A file without a title goes by its own name.
pub fn song(uri: &str, file: &Path) -> Option<PlayableItem> {
    let mut item = crate::session_reads::local_song(uri)?;
    if let PlayableItem::Track(track) = &mut item
        && track.name.is_empty()
    {
        track.name = file.file_stem()?.to_string_lossy().into_owned();
    }
    Some(item)
}

/// The songs in `files` by artist and album. An album's songs follow their
/// file names, which usually begin with the track number: the URI has none.
pub fn songs(files: &LocalFiles) -> Vec<PlayableItem> {
    let mut songs: Vec<_> = files
        .iter()
        .filter_map(|(uri, file)| {
            let item = song(uri, file)?;
            let PlayableItem::Track(track) = &item else {
                return None;
            };
            let album = track.album.as_ref().map(|album| album.name.to_lowercase());
            let key = (track.artist_names().to_lowercase(), album, file, uri);
            Some((key, item))
        })
        .collect();
    songs.sort_by(|(a, _), (b, _)| a.cmp(b));
    songs.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    #[test]
    fn songs_follow_artist_album_and_file_and_always_have_a_name() {
        let files: HashMap<String, PathBuf> = [
            ("spotify:local:beta:One:Opener:100", "/m/1.mp3"),
            ("spotify:local:Alpha:Two:A+Closer:100", "/m/two/02.mp3"),
            ("spotify:local:Alpha:Two:Z%26A:100", "/m/two/01.mp3"),
            ("spotify:local:Alpha:::60", "/m/Voice memo.mp3"),
            ("spotify:track:no", "/m/no.mp3"),
        ]
        .map(|(uri, file)| (uri.to_owned(), file.into()))
        .into();
        let names: Vec<_> = songs(&files.into())
            .iter()
            .map(|item| item.name().to_owned())
            .collect();
        assert_eq!(names, ["Voice memo", "Z&A", "A Closer", "Opener"]);
    }
}
