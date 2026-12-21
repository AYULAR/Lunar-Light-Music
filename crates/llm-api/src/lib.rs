//! Pear-compatible local HTTP API, Discord Rich Presence, and Last.fm Scrobbler.

pub mod discord;
pub mod lastfm;
pub mod server;
pub mod updater;

pub use discord::{
    build_discord_activity, encode_discord_frame, should_push_activity, DiscordRpcClient,
};
pub use lastfm::{
    clean_artist_for_scrobble, scrobble_threshold_sec, sign_lastfm_params, LastfmController,
    LastfmStatus,
};
pub use server::{
    is_allowed_host_header, is_authorized_request, ApiCommand, ApiSearchFn, ApiServerController,
    ApiSnapshot,
};
pub use updater::{
    compare_versions, sanitize_release_url, UpdateController, UpdateState, UpdateStatus,
};
