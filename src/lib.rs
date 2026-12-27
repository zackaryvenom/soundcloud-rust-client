use adblock::{
    lists::{FilterSet, ParseOptions},
    request::Request,
    Engine,
};

const LOCAL_FILTERS: &str = r#"
||ads.soundcloud.com^
||ads.scdn.co^
||doubleclick.net^
||googlesyndication.com^
||googleadservices.com^
||adservice.google.com^
||amazon-adsystem.com^
||adnxs.com^
||adsrvr.org^
||criteo.com^
||taboola.com^
||outbrain.com^
||api.soundcloud.com/ads^
||api-v2.soundcloud.com/ads^
||delivery-cdn-cf.adswizz.com/soundcloud_newEnco/ad_*.mp3$media
"#;

/// Where the local-library view sits, in logical pixels.
#[derive(Debug, PartialEq)]
pub struct ViewBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub narrow: bool,
}

/// Width taken by the player column; matches the layout in `ui/shell.css`.
const STAGE_COLUMN: f64 = 364.0;
const PLAYER_BAR: f64 = 88.0;

/// The player is a left column in wide windows and a bottom bar in narrow ones.
/// The local view must leave SoundCloud's player visible, unless a local song is
/// playing, in which case the local view draws the player in that same place.
pub fn local_view_bounds(
    width: f64,
    height: f64,
    library_open: bool,
    local_playing: bool,
) -> ViewBounds {
    let narrow = width < 900.0;
    let (x, y, view_width, view_height) = match (library_open, local_playing, narrow) {
        (true, true, _) => (0.0, 0.0, width, height),
        (true, false, false) => (STAGE_COLUMN, 0.0, width - STAGE_COLUMN, height),
        (true, false, true) => (0.0, 0.0, width, height - PLAYER_BAR),
        (false, _, false) => (0.0, 0.0, STAGE_COLUMN.min(width), height),
        (false, _, true) => (
            0.0,
            (height - PLAYER_BAR).max(0.0),
            width,
            PLAYER_BAR.min(height),
        ),
    };
    ViewBounds {
        x,
        y,
        width: view_width.max(1.0),
        height: view_height.max(1.0),
        narrow,
    }
}

pub fn build_filter_engine(filter_lists: impl IntoIterator<Item = String>) -> Engine {
    let mut filter_set = FilterSet::new(false);
    filter_set.add_filter_list(LOCAL_FILTERS.to_owned(), ParseOptions::default());
    for list in filter_lists {
        filter_set.add_filter_list(list, ParseOptions::default());
    }
    Engine::new_with_filter_set(filter_set)
}

pub fn should_block(engine: &Engine, raw_url: &str, source_url: &str, request_type: &str) -> bool {
    let Ok(request) = Request::new(raw_url, source_url, request_type, "GET") else {
        return false;
    };
    engine.check_network_request(&request).should_block()
}

#[cfg(test)]
mod tests {
    use super::{build_filter_engine, local_view_bounds, should_block};

    #[test]
    fn local_view_leaves_the_player_visible() {
        let beside = local_view_bounds(1200.0, 800.0, true, false);
        assert_eq!(
            (beside.x, beside.width, beside.height),
            (364.0, 836.0, 800.0)
        );
        let playing_elsewhere = local_view_bounds(1200.0, 800.0, false, true);
        assert_eq!((playing_elsewhere.x, playing_elsewhere.width), (0.0, 364.0));
        let narrow = local_view_bounds(700.0, 800.0, false, true);
        assert_eq!(
            (narrow.y, narrow.height, narrow.narrow),
            (712.0, 88.0, true)
        );
        let narrow_library = local_view_bounds(700.0, 800.0, true, false);
        assert_eq!(narrow_library.height, 712.0);
    }

    const SOURCE: &str = "https://soundcloud.com/";

    #[test]
    fn blocks_known_soundcloud_ad_audio_but_not_other_audio() {
        let engine = build_filter_engine([]);

        assert!(should_block(
            &engine,
            "https://delivery-cdn-cf.adswizz.com/soundcloud_newEnco/ad_test.mp3",
            SOURCE,
            "media"
        ));
        assert!(!should_block(
            &engine,
            "https://delivery-cdn-cf.adswizz.com/soundcloud_newEnco/track.mp3",
            SOURCE,
            "media"
        ));
    }

    #[test]
    fn applies_filter_lists_and_their_exceptions() {
        let engine = build_filter_engine([String::from(
            "||example.test^$media\n@@||example.test/allowed.mp3$media",
        )]);

        assert!(should_block(
            &engine,
            "https://example.test/ad.mp3",
            SOURCE,
            "media"
        ));
        assert!(!should_block(
            &engine,
            "https://example.test/allowed.mp3",
            SOURCE,
            "media"
        ));
    }

    #[test]
    fn matches_supported_ad_domains_and_soundcloud_ad_api() {
        let engine = build_filter_engine([]);

        assert!(should_block(
            &engine,
            "https://cdn.ads.scdn.co/banner",
            SOURCE,
            "image"
        ));
        assert!(should_block(
            &engine,
            "https://api-v2.soundcloud.com/ads",
            SOURCE,
            "fetch"
        ));
        assert!(!should_block(
            &engine,
            "https://api-v2.soundcloud.com/users/ads",
            SOURCE,
            "fetch"
        ));
    }
}
