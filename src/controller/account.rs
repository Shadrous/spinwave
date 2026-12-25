//! Changes to the user's YouTube Music account: likes and playlists.

use super::{client, worker, Controller, Done};
use crate::models::Track;
use crate::state::{Card, Rows};

// shortcut: only the newest liked songs are seeded; older likes read unliked
// until toggled. Raise it (one request per 100) if that bites.
const LIKED_LIMIT: usize = 5000;

impl Controller {
    pub(super) fn load_liked(&self) {
        if !self.s.logged_in.get_untracked() {
            return;
        }
        let gen = self.account_gen;
        worker("liked-songs", &self.post, move |post| {
            let Some((yt, runtime)) = client() else {
                return;
            };
            let ids = crate::ytmusic::library::liked_video_ids(&yt, LIKED_LIMIT);
            match runtime.block_on(ids) {
                Ok(ids) => post.send(Done::Liked(gen, ids)),
                Err(()) => eprintln!("liked songs load failed"),
            }
        });
    }

    pub(crate) fn finish_liked(&mut self, ids: std::collections::HashSet<String>) {
        self.liked = ids;
        for (id, liked) in &self.rated {
            if *liked {
                self.liked.insert(id.clone());
            } else {
                self.liked.remove(id);
            }
        }
        let current = self.s.video_id.get_untracked();
        self.s.liked.set(self.liked.contains(&current));
    }

    /// Like the song, or take the like back.
    pub fn toggle_like(&mut self, video_id: &str) {
        let like = !self.liked.contains(video_id);
        self.rate(video_id, if like { "LIKE" } else { "INDIFFERENT" });
    }

    pub fn dislike(&mut self, video_id: &str) {
        self.rate(video_id, "DISLIKE");
        self.toast("Noted: you'll hear less like this");
    }

    /// Show the rating now and send it on a worker.
    fn rate(&mut self, video_id: &str, rating: &'static str) {
        if video_id.is_empty() || !self.s.logged_in.get_untracked() {
            return;
        }
        let liked = rating == "LIKE";
        if liked {
            self.liked.insert(video_id.to_string());
        } else {
            self.liked.remove(video_id);
        }
        self.rated.insert(video_id.to_string(), liked);
        if self.s.video_id.get_untracked() == video_id {
            self.s.liked.set(liked);
        }
        let video_id = video_id.to_string();
        worker("rate-song", &self.post, move |post| {
            let sent = client()
                .is_some_and(|(yt, rt)| rt.block_on(yt.rate_song(&video_id, rating)).is_ok());
            if !sent {
                post.send(Done::Toast("Couldn't save your rating".into()));
            }
        });
    }

    /// Add a song to one of the account's playlists.
    pub fn add_to_playlist(&mut self, song: &Track, playlist: &Card) {
        let (video_id, id, title) = (
            song.video_id.clone(),
            playlist.id.clone(),
            playlist.title.clone(),
        );
        worker("add-to-playlist", &self.post, move |post| {
            let added = client().is_some_and(|(yt, rt)| {
                rt.block_on(yt.add_playlist_items(&id, Some(vec![video_id]), None, true))
                    .is_ok()
            });
            post.send(Done::Toast(if added {
                format!("Added to {title}")
            } else {
                format!("Couldn't add it to {title}")
            }));
        });
    }

    /// Whether a row of the open playlist can be taken out of it: YouTube
    /// Music only gives rows of the user's own playlists a row id.
    pub(super) fn can_remove_from_playlist(&self, song: &Track) -> bool {
        !song.set_video_id.is_empty() && self.playlist.id.trim_start_matches("VL") != "LM"
    }

    /// Take a song out of the open playlist.
    pub fn remove_from_playlist(&mut self, song: &Track) {
        let id = self.playlist.id.clone();
        crate::ytmusic::library::forget_playlist_row(&id, &song.video_id);
        let rows = self.s.playlist_songs.get_untracked();
        let kept = rows.iter().filter(|r| r.set_video_id != song.set_video_id);
        self.s
            .playlist_songs
            .set(Rows::new(kept.cloned().collect()));
        let videos = vec![serde_json::json!({
            "videoId": song.video_id,
            "setVideoId": song.set_video_id,
        })];
        worker("remove-from-playlist", &self.post, move |post| {
            let removed = client().is_some_and(|(yt, rt)| {
                rt.block_on(yt.remove_playlist_items(&id, &videos)).is_ok()
            });
            post.send(Done::Toast(
                if removed {
                    "Removed from the playlist"
                } else {
                    "Couldn't remove it from the playlist"
                }
                .into(),
            ));
        });
    }

    pub fn copy_link(&mut self, song: &Track) {
        let link = format!("https://music.youtube.com/watch?v={}", song.video_id);
        self.toast(if rugkit::clipboard::set_text(&link) {
            "Song link copied"
        } else {
            "Couldn't reach the clipboard"
        });
    }
}
