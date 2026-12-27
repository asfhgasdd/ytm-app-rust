use crate::model::{
    parse_duration_text, AccountInfo, ArtistDetail, HomePage, MoodChip, PlaylistDetail, RankTrend,
    SearchResults, Shelf, ShelfItem, ShelfItemKind, ShelfLayout, TimedLyricLine, Track,
    TrackLyrics, TrackRelated,
};
use serde_json::Value;

/// Join all `runs[].text` inside a YouTube JSON text object.
pub fn extract_runs_text(val: &Value) -> String {
    if let Some(simple) = val.get("simpleText").and_then(|v| v.as_str()) {
        return simple.to_string();
    }
    val.get("runs")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                .collect::<String>()
        })
        .unwrap_or_default()
}

/// Extract the highest-resolution thumbnail URL and upgrade Google CDN (`lh3.googleusercontent.com`)
/// size tokens (`=w120-h120-...` / `=w226-h226-...`) to crisp 544×544 Retina artwork.
pub fn extract_best_thumbnail(val: &Value) -> Option<String> {
    let thumbs = val
        .pointer("/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| val.pointer("/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/croppedSquareThumbnailRenderer/thumbnail/thumbnails"))
        .and_then(|v| v.as_array())?;

    if thumbs.is_empty() {
        return None;
    }

    let chosen = thumbs
        .iter()
        .filter_map(|t| {
            let url = t.get("url").and_then(|u| u.as_str())?;
            let w = t.get("width").and_then(|w| w.as_u64()).unwrap_or(0);
            Some((url, w))
        })
        .max_by_key(|(_, w)| *w)
        .map(|(u, _)| u.to_string())?;

    Some(upgrade_thumb_resolution(&normalize_thumb_url(&chosen)))
}

/// Upgrade Google Photos / YouTube Music CDN sizing suffixes (`=w120-h120-...`, `=w226-h226-...`,
/// `=s120-...`) to crisp `=w544-h544-l90-rj` without breaking non-Google URLs.
fn upgrade_thumb_resolution(url: &str) -> String {
    if url.contains("googleusercontent.com/") || url.contains("ggpht.com/") {
        if let Some(eq_idx) = url.rfind('=') {
            let suffix = &url[eq_idx + 1..];
            if suffix.starts_with('w') || suffix.starts_with('s') {
                return format!("{}=w544-h544-l90-rj", &url[..eq_idx]);
            }
        }
    }
    url.to_string()
}

fn normalize_thumb_url(url: &str) -> String {
    if url.starts_with("//") {
        format!("https:{url}")
    } else {
        url.to_string()
    }
}

/// Extract the highest-resolution thumbnail URL without squaring wide header banners.
fn extract_raw_best_thumbnail(val: &Value) -> Option<String> {
    let arr = val
        .pointer("/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| val.pointer("/croppedSquareThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/thumbnails"))
        .or_else(|| val.get("thumbnails"))
        .and_then(|v| v.as_array())?;

    arr.iter()
        .filter_map(|t| {
            let url = t.get("url")?.as_str()?;
            let w = t.get("width").and_then(|w| w.as_u64()).unwrap_or(0);
            Some((url, w))
        })
        .max_by_key(|(_, w)| *w)
        .map(|(u, _)| normalize_thumb_url(u))
}

/// Parse full Home / Mood browse response: mood filter chips, shelves (with straplines,
/// avatars, More/Play-all buttons, and 4-row compact grid detection), backdrop banner,
/// and continuation token for infinite scrolling!
pub fn parse_home_page(root: &Value) -> HomePage {
    let section_list = root.pointer(
        "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer",
    );

    let backdrop_url = root
        .get("background")
        .and_then(extract_raw_best_thumbnail);

    let mut chips = Vec::new();
    if let Some(chip_arr) = section_list
        .and_then(|sl| sl.pointer("/header/chipCloudRenderer/chips"))
        .and_then(|v| v.as_array())
    {
        for c in chip_arr {
            let Some(cr) = c.get("chipCloudChipRenderer") else {
                continue;
            };
            let label = cr.get("text").map(extract_runs_text).unwrap_or_default();
            if label.is_empty() {
                continue;
            }
            let is_selected = cr
                .get("isSelected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let endpoint = cr.pointer("/navigationEndpoint/browseEndpoint");
            let browse_id = endpoint
                .and_then(|e| e.get("browseId"))
                .and_then(|v| v.as_str())
                .unwrap_or("FEmusic_home")
                .to_string();
            let params = endpoint
                .and_then(|e| e.get("params"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !params.is_empty() {
                chips.push(MoodChip {
                    label,
                    browse_id,
                    params,
                    is_selected,
                });
            }
        }
    }

    let mut shelves = Vec::new();
    let mut continuation = section_list.and_then(extract_section_continuation);

    if let Some(sections) = section_list
        .and_then(|sl| sl.get("contents"))
        .and_then(|v| v.as_array())
    {
        shelves = parse_section_shelves(sections, &mut continuation);
    }

    HomePage {
        chips,
        shelves,
        continuation,
        backdrop_url,
    }
}

/// Parse a subsequent `browse` continuation response for Home (loads shelves 4..N).
pub fn parse_home_continuation(root: &Value) -> (Vec<Shelf>, Option<String>) {
    let mut continuation = None;
    let mut shelves = Vec::new();

    if let Some(sl) = root.pointer("/continuationContents/sectionListContinuation") {
        continuation = extract_section_continuation(sl);
        if let Some(sections) = sl.get("contents").and_then(|v| v.as_array()) {
            shelves = parse_section_shelves(sections, &mut continuation);
        }
    } else if let Some(actions) = root
        .get("onResponseReceivedActions")
        .and_then(|v| v.as_array())
    {
        for act in actions {
            if let Some(items) = act
                .pointer("/appendContinuationItemsAction/continuationItems")
                .and_then(|v| v.as_array())
            {
                shelves.extend(parse_section_shelves(items, &mut continuation));
            }
        }
    }

    (shelves, continuation)
}

fn extract_section_continuation(sl: &Value) -> Option<String> {
    sl.pointer("/continuations/0/nextContinuationData/continuation")
        .or_else(|| sl.pointer("/continuations/0/reloadContinuationData/continuation"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn parse_section_shelves(sections: &[Value], continuation: &mut Option<String>) -> Vec<Shelf> {
    let mut shelves = Vec::new();

    for sec in sections {
        if continuation.is_none() {
            if let Some(tok) = sec
                .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                *continuation = Some(tok.to_string());
            }
        }

        if let Some(carousel) = sec.get("musicCarouselShelfRenderer") {
            let hdr = carousel.pointer("/header/musicCarouselShelfBasicHeaderRenderer");
            let title = hdr
                .and_then(|h| h.get("title"))
                .map(extract_runs_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Recommended".to_string());
            let strapline = hdr
                .and_then(|h| h.get("strapline"))
                .map(extract_runs_text)
                .filter(|s| !s.is_empty());
            let header_thumbnail_url = hdr
                .and_then(|h| h.get("thumbnail"))
                .and_then(extract_best_thumbnail);

            let more_btn = hdr.and_then(|h| h.pointer("/moreContentButton/buttonRenderer"));
            let more_label = more_btn
                .and_then(|b| b.get("text"))
                .map(extract_runs_text)
                .filter(|s| !s.is_empty());
            let more_browse_id = more_btn
                .and_then(|b| b.pointer("/navigationEndpoint/browseEndpoint/browseId"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            let num_per_col = carousel
                .get("numItemsPerColumn")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                })
                .unwrap_or(0) as usize;

            let mut items = Vec::new();
            let mut two_row_count = 0usize;
            let mut list_row_count = 0usize;
            let mut nav_btn_count = 0usize;

            if let Some(contents) = carousel.get("contents").and_then(|c| c.as_array()) {
                for entry in contents {
                    if let Some(two_row) = entry.get("musicTwoRowItemRenderer") {
                        if let Some(item) = parse_two_row_item(two_row) {
                            two_row_count += 1;
                            items.push(item);
                        }
                    } else if let Some(list_item) = entry.get("musicResponsiveListItemRenderer") {
                        if let Some(track) = parse_responsive_list_track(list_item, None, None) {
                            // Preserve full rich YouTube Music subtitle (artist • plays • album)
                            let full_sub = list_item
                                .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text")
                                .map(extract_runs_text)
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| track.artist_display());
                            let (rank, rank_trend) = parse_rank_and_trend(list_item);
                            let title = track.title.clone();
                            let thumb = track.thumbnail_url.clone();
                            list_row_count += 1;
                            let mut si = ShelfItem::simple(
                                title,
                                full_sub,
                                thumb,
                                ShelfItemKind::Track(track),
                            );
                            si.rank = rank;
                            si.rank_trend = rank_trend;
                            items.push(si);
                        }
                    } else if let Some(nav_btn) = entry.get("musicNavigationButtonRenderer") {
                        if let Some(item) = parse_navigation_button_item(nav_btn) {
                            nav_btn_count += 1;
                            items.push(item);
                        }
                    }
                }
            }

            if !items.is_empty() {
                let layout = if nav_btn_count > 0 && nav_btn_count >= two_row_count {
                    ShelfLayout::MoodGrid
                } else if list_row_count > two_row_count || num_per_col >= 2 {
                    ShelfLayout::CompactColumns
                } else {
                    ShelfLayout::Carousel
                };
                let rows_per_column = match layout {
                    ShelfLayout::MoodGrid | ShelfLayout::CompactColumns => num_per_col.clamp(3, 4),
                    _ => 1,
                };
                shelves.push(Shelf {
                    title,
                    strapline,
                    header_thumbnail_url,
                    more_label,
                    more_browse_id,
                    layout,
                    rows_per_column,
                    items,
                });
            }
        } else if let Some(grid) = sec.get("gridRenderer") {
            let title = grid
                .pointer("/header/gridHeaderRenderer/title")
                .map(extract_runs_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_default();
            let mut items = Vec::new();
            let mut has_icon_cards = false;
            let mut has_mood_stripes = false;
            if let Some(grid_items) = grid.get("items").and_then(|v| v.as_array()) {
                for entry in grid_items {
                    if let Some(nav_btn) = entry.get("musicNavigationButtonRenderer") {
                        if let Some(item) = parse_navigation_button_item(nav_btn) {
                            if let ShelfItemKind::Category {
                                ref icon_type,
                                ref stripe_rgb,
                                ..
                            } = item.kind
                            {
                                if icon_type.is_some() {
                                    has_icon_cards = true;
                                }
                                if stripe_rgb.is_some() {
                                    has_mood_stripes = true;
                                }
                            }
                            items.push(item);
                        }
                    } else if let Some(two_row) = entry.get("musicTwoRowItemRenderer") {
                        if let Some(item) = parse_two_row_item(two_row) {
                            items.push(item);
                        }
                    }
                }
            }
            if !items.is_empty() {
                let layout = if has_icon_cards && !has_mood_stripes {
                    ShelfLayout::NavCards
                } else if has_mood_stripes {
                    ShelfLayout::MoodGrid
                } else {
                    ShelfLayout::Carousel
                };
                shelves.push(Shelf {
                    title,
                    strapline: None,
                    header_thumbnail_url: None,
                    more_label: None,
                    more_browse_id: None,
                    layout,
                    rows_per_column: if layout == ShelfLayout::MoodGrid { 4 } else { 1 },
                    items,
                });
            }
        } else if let Some(shelf) = sec.get("musicShelfRenderer") {
            let title = shelf
                .get("title")
                .map(extract_runs_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Quick picks".to_string());
            let mut items = Vec::new();
            if let Some(contents) = shelf.get("contents").and_then(|c| c.as_array()) {
                for entry in contents {
                    if let Some(list_item) = entry.get("musicResponsiveListItemRenderer") {
                        if let Some(track) = parse_responsive_list_track(list_item, None, None) {
                            let full_sub = list_item
                                .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text")
                                .map(extract_runs_text)
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| track.artist_display());
                            let (rank, rank_trend) = parse_rank_and_trend(list_item);
                            let title = track.title.clone();
                            let thumb = track.thumbnail_url.clone();
                            let mut si = ShelfItem::simple(
                                title,
                                full_sub,
                                thumb,
                                ShelfItemKind::Track(track),
                            );
                            si.rank = rank;
                            si.rank_trend = rank_trend;
                            items.push(si);
                        }
                    }
                }
            }
            if !items.is_empty() {
                shelves.push(Shelf {
                    title,
                    strapline: None,
                    header_thumbnail_url: None,
                    more_label: Some("Play all".to_string()),
                    more_browse_id: None,
                    layout: ShelfLayout::CompactColumns,
                    rows_per_column: 4,
                    items,
                });
            }
        }
    }

    shelves
}

fn parse_rank_and_trend(list_item: &Value) -> (Option<String>, RankTrend) {
    let Some(idx_col) = list_item.pointer("/customIndexColumn/musicCustomIndexColumnRenderer") else {
        return (None, RankTrend::None);
    };
    let rank = idx_col
        .get("text")
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());
    let icon_type = idx_col
        .pointer("/icon/iconType")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let trend = match icon_type {
        "ARROW_DROP_UP" => RankTrend::Up,
        "ARROW_DROP_DOWN" => RankTrend::Down,
        "ARROW_CHART_NEUTRAL" => RankTrend::Neutral,
        _ => RankTrend::None,
    };
    (rank, trend)
}

/// Parse a `musicNavigationButtonRenderer` (used for Explore top 3 cards & Moods & genres stripe pills).
fn parse_navigation_button_item(btn: &Value) -> Option<ShelfItem> {
    let title = btn.get("buttonText").map(extract_runs_text)?;
    if title.is_empty() {
        return None;
    }
    let endpoint = btn.pointer("/clickCommand/browseEndpoint");
    let browse_id = endpoint
        .and_then(|e| e.get("browseId"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())?
        .to_string();
    let params = endpoint
        .and_then(|e| e.get("params"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let stripe_rgb = btn
        .pointer("/solid/leftStripeColor")
        .and_then(|v| v.as_u64())
        .map(|argb| {
            let r = ((argb >> 16) & 0xFF) as u8;
            let g = ((argb >> 8) & 0xFF) as u8;
            let b = (argb & 0xFF) as u8;
            [r, g, b]
        });

    let icon_type = btn
        .pointer("/iconStyle/icon/iconType")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    Some(ShelfItem::simple(
        title,
        String::new(),
        None,
        ShelfItemKind::Category {
            browse_id,
            params,
            stripe_rgb,
            icon_type,
        },
    ))
}

/// Parse a `musicTwoRowItemRenderer` (used in carousels & library grid).
pub fn parse_two_row_item(item: &Value) -> Option<ShelfItem> {
    let title = item.get("title").map(extract_runs_text)?;
    if title.is_empty() {
        return None;
    }
    let subtitle = item.get("subtitle").map(extract_runs_text).unwrap_or_default();
    let aspect = item
        .get("aspectRatio")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let is_widescreen = aspect.contains("16_9") || aspect.contains("RECTANGLE");
    let thumb_crop = item
        .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnailCrop")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let crop_circle = thumb_crop.contains("CIRCLE");

    let thumbnail_url = if is_widescreen {
        item.get("thumbnailRenderer")
            .and_then(extract_raw_best_thumbnail)
    } else {
        item.get("thumbnailRenderer")
            .and_then(extract_best_thumbnail)
    };

    let nav = item.get("navigationEndpoint");

    // 1. Direct playable track (watchEndpoint)
    if let Some(video_id) = nav
        .and_then(|n| n.pointer("/watchEndpoint/videoId"))
        .and_then(|v| v.as_str())
    {
        let artists = split_artists_from_subtitle(&subtitle);
        let artist_browse_id = item
            .pointer("/subtitle/runs")
            .and_then(|v| v.as_array())
            .and_then(|runs| {
                runs.iter().find_map(|r| {
                    let bid = r.pointer("/navigationEndpoint/browseEndpoint/browseId")?.as_str()?;
                    let pt = r
                        .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if pt.contains("ARTIST") || bid.starts_with("UC") {
                        Some(bid.to_string())
                    } else {
                        None
                    }
                })
            });
        let track = Track {
            video_id: video_id.to_string(),
            title: title.clone(),
            artists,
            artist_browse_id,
            album: None,
            album_browse_id: None,
            duration_secs: None,
            duration_text: None,
            thumbnail_url: thumbnail_url.clone(),
            is_explicit: has_explicit_badge(item),
            is_liked: None,
            is_disliked: None,
            local_audio_path: None,
            local_thumb_path: None,
            file_size_bytes: None,
            audio_format: None,
        };
        let mut si = ShelfItem::simple(title, subtitle, thumbnail_url, ShelfItemKind::Track(track));
        si.is_widescreen = is_widescreen;
        si.is_circle = crop_circle;
        return Some(si);
    }

    // 2. Browseable playlist, album, artist, or user profile
    if let Some(browse_id) = nav
        .and_then(|n| n.pointer("/browseEndpoint/browseId"))
        .and_then(|v| v.as_str())
    {
        let page_type = nav
            .and_then(|n| {
                n.pointer("/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            })
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let playlist_id = item
            .pointer("/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchPlaylistEndpoint/playlistId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let kind = if page_type.contains("ALBUM") || browse_id.starts_with("MPREb_") {
            ShelfItemKind::Album {
                browse_id: browse_id.to_string(),
            }
        } else if page_type.contains("ARTIST")
            || page_type.contains("USER_CHANNEL")
            || browse_id.starts_with("UC")
        {
            ShelfItemKind::Artist {
                browse_id: browse_id.to_string(),
            }
        } else {
            ShelfItemKind::Playlist {
                browse_id: browse_id.to_string(),
                playlist_id,
            }
        };

        let mut si = ShelfItem::simple(title, subtitle, thumbnail_url, kind);
        si.is_widescreen = is_widescreen;
        si.is_circle = si.is_circle || crop_circle;
        return Some(si);
    }

    // 3. Watch playlist endpoint directly (e.g. Mixes / Radio)
    if let Some(playlist_id) = nav
        .and_then(|n| n.pointer("/watchPlaylistEndpoint/playlistId"))
        .and_then(|v| v.as_str())
    {
        let browse_id = if playlist_id.starts_with("VL") {
            playlist_id.to_string()
        } else {
            format!("VL{playlist_id}")
        };
        let mut si = ShelfItem::simple(
            title,
            subtitle,
            thumbnail_url,
            ShelfItemKind::Playlist {
                browse_id,
                playlist_id: Some(playlist_id.to_string()),
            },
        );
        si.is_widescreen = is_widescreen;
        si.is_circle = crop_circle;
        return Some(si);
    }

    None
}

/// Parse a `musicResponsiveListItemRenderer` into a `Track` (if playable).
pub fn parse_responsive_list_track(
    item: &Value,
    fallback_album: Option<&str>,
    fallback_thumb: Option<&str>,
) -> Option<Track> {
    let video_id = item
        .pointer("/playlistItemData/videoId")
        .or_else(|| item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId"))
        .or_else(|| item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/videoId"))
        .or_else(|| item.pointer("/navigationEndpoint/watchEndpoint/videoId"))
        .or_else(|| {
            item.pointer("/menu/menuRenderer/items")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    arr.iter().find_map(|m| {
                        m.pointer("/menuNavigationItemRenderer/navigationEndpoint/watchEndpoint/videoId")
                            .or_else(|| m.pointer("/menuServiceItemRenderer/serviceEndpoint/queueAddEndpoint/queueTarget/videoId"))
                            .or_else(|| m.pointer("/menuNavigationItemRenderer/navigationEndpoint/watchPlaylistEndpoint/videoId"))
                    })
                })
        })
        .and_then(|v| v.as_str())?
        .to_string();

    if video_id.is_empty() {
        return None;
    }

    let flex_cols = item.get("flexColumns").and_then(|v| v.as_array());
    let title = flex_cols
        .and_then(|c| c.first())
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(extract_runs_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled Track".to_string());

    let mut artists = Vec::new();
    let mut artist_browse_id: Option<String> = None;
    let mut album: Option<String> = fallback_album.map(|s| s.to_string());
    let mut album_browse_id: Option<String> = None;
    let mut duration_text: Option<String> = None;

    // Inspect flex columns 1..N for artists, album, and duration
    if let Some(cols) = flex_cols {
        for col in cols.iter().skip(1) {
            if let Some(runs) = col
                .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
                .and_then(|r| r.as_array())
            {
                for run in runs {
                    let text = run.get("text").and_then(|t| t.as_str()).unwrap_or("").trim();
                    if text.is_empty() || text == "•" || text == "·" || text == "," || text == "&" {
                        continue;
                    }
                    let page_type = run
                        .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let browse_id = run
                        .pointer("/navigationEndpoint/browseEndpoint/browseId")
                        .and_then(|v| v.as_str());

                    if page_type.contains("ARTIST") || browse_id.map(|b| b.starts_with("UC")).unwrap_or(false) {
                        if artist_browse_id.is_none() {
                            artist_browse_id = browse_id.map(|s| s.to_string());
                        }
                        if !artists.contains(&text.to_string()) {
                            artists.push(text.to_string());
                        }
                    } else if page_type.contains("ALBUM") || browse_id.map(|b| b.starts_with("MPREb_")).unwrap_or(false) {
                        album = Some(text.to_string());
                        album_browse_id = browse_id.map(|s| s.to_string());
                    } else if parse_duration_text(text).is_some() {
                        duration_text = Some(text.to_string());
                    } else if !is_noise_label(text) && artists.is_empty() {
                        artists.push(text.to_string());
                    }
                }
            }
        }
    }

    // Fallback: extract artist/album browseId from the track's Innertube menu items if missing
    if artist_browse_id.is_none() || album_browse_id.is_none() {
        if let Some(menu_items) = item.pointer("/menu/menuRenderer/items").and_then(|v| v.as_array()) {
            for m in menu_items {
                if let Some(ep) = m.pointer("/menuNavigationItemRenderer/navigationEndpoint/browseEndpoint") {
                    let bid = ep.get("browseId").and_then(|v| v.as_str()).unwrap_or("");
                    let pt = ep
                        .pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if artist_browse_id.is_none() && (pt.contains("ARTIST") || bid.starts_with("UC")) {
                        artist_browse_id = Some(bid.to_string());
                    } else if album_browse_id.is_none() && (pt.contains("ALBUM") || bid.starts_with("MPREb_")) {
                        album_browse_id = Some(bid.to_string());
                    }
                }
            }
        }
    }

    // Fixed columns usually hold duration text (e.g. "3:42")
    if duration_text.is_none() {
        if let Some(fixed) = item.get("fixedColumns").and_then(|f| f.as_array()) {
            for col in fixed {
                let text = col
                    .pointer("/musicResponsiveListItemFixedColumnRenderer/text")
                    .map(extract_runs_text)
                    .unwrap_or_default();
                if parse_duration_text(&text).is_some() {
                    duration_text = Some(text);
                    break;
                }
            }
        }
    }

    let duration_secs = duration_text.as_deref().and_then(parse_duration_text);
    let thumbnail_url = item
        .get("thumbnail")
        .and_then(extract_best_thumbnail)
        .or_else(|| fallback_thumb.map(|s| s.to_string()));

    Some(Track {
        video_id,
        title,
        artists,
        artist_browse_id,
        album,
        album_browse_id,
        duration_secs,
        duration_text,
        thumbnail_url,
        is_explicit: has_explicit_badge(item),
        is_liked: None,
        is_disliked: None,
        local_audio_path: None,
        local_thumb_path: None,
        file_size_bytes: None,
        audio_format: None,
    })
}

/// Parse a `musicResponsiveListItemRenderer` that represents an album, playlist, or artist.
fn parse_responsive_list_shelf_item(item: &Value) -> Option<ShelfItem> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(|v| v.as_str())?
        .to_string();

    let page_type = item
        .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let flex_cols = item.get("flexColumns").and_then(|v| v.as_array())?;
    let title = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(extract_runs_text)
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let subtitle = flex_cols
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(extract_runs_text)
        .unwrap_or_default();
    let thumbnail_url = item.get("thumbnail").and_then(extract_best_thumbnail);

    let kind = if page_type.contains("ALBUM") || browse_id.starts_with("MPREb_") {
        ShelfItemKind::Album { browse_id }
    } else if page_type.contains("ARTIST") || browse_id.starts_with("UC") {
        ShelfItemKind::Artist { browse_id }
    } else {
        ShelfItemKind::Playlist {
            browse_id,
            playlist_id: None,
        }
    };

    Some(ShelfItem::simple(title, subtitle, thumbnail_url, kind))
}

/// Helper to push a parsed `musicResponsiveListItemRenderer` into `SearchResults`.
fn push_search_list_item(out: &mut SearchResults, li: &Value, shelf_title_hint: &str) {
    if let Some(track) = parse_responsive_list_track(li, None, None) {
        if !out.tracks.iter().any(|t| t.video_id == track.video_id) {
            out.tracks.push(track);
        }
        return;
    }
    if let Some(item) = parse_responsive_list_shelf_item(li) {
        match &item.kind {
            ShelfItemKind::Album { browse_id } => {
                if !out.albums.iter().any(|a| matches!(&a.kind, ShelfItemKind::Album { browse_id: b } if b == browse_id)) {
                    out.albums.push(item);
                }
            }
            ShelfItemKind::Artist { browse_id } => {
                if !out.artists.iter().any(|a| matches!(&a.kind, ShelfItemKind::Artist { browse_id: b } if b == browse_id)) {
                    out.artists.push(item);
                }
            }
            ShelfItemKind::Playlist { browse_id, .. } => {
                if shelf_title_hint.contains("album") {
                    out.albums.push(item);
                } else if !out.playlists.iter().any(|p| matches!(&p.kind, ShelfItemKind::Playlist { browse_id: b, .. } if b == browse_id)) {
                    out.playlists.push(item);
                }
            }
            ShelfItemKind::Track(t) => {
                if !out.tracks.iter().any(|x| x.video_id == t.video_id) {
                    out.tracks.push(t.clone());
                }
            }
            ShelfItemKind::Category { .. } => {}
        }
    }
}

/// Parse YouTube Music search response (supports 2026 `itemSectionRenderer` + `musicShelfRenderer` + `musicCardShelfRenderer`).
pub fn parse_search_results(root: &Value, query: &str) -> SearchResults {
    let mut out = SearchResults {
        query: query.to_string(),
        ..Default::default()
    };

    let sections = root
        .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(|v| v.as_array());

    let Some(sections) = sections else {
        return out;
    };

    for sec in sections {
        // 1. Top Result card (`musicCardShelfRenderer`)
        if let Some(card) = sec.get("musicCardShelfRenderer") {
            let title = card.get("title").map(extract_runs_text).unwrap_or_default();
            let subtitle = card.get("subtitle").map(extract_runs_text).unwrap_or_default();
            let thumb = card.get("thumbnail").and_then(extract_best_thumbnail);

            // Check explicit browseEndpoint FIRST (Albums / EPs / Artists / Playlists) so an EP/Album
            // with a Play button isn't misclassified as a single track with `--:--` duration!
            let browse_id = card
                .pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId")
                .or_else(|| card.pointer("/onTap/browseEndpoint/browseId"))
                .and_then(|v| v.as_str());
            let title_video_id = card
                .pointer("/title/runs/0/navigationEndpoint/watchEndpoint/videoId")
                .or_else(|| card.pointer("/onTap/watchEndpoint/videoId"))
                .and_then(|v| v.as_str());

            if let Some(vid) = title_video_id {
                let track = Track {
                    video_id: vid.to_string(),
                    title: title.clone(),
                    artists: split_artists_from_subtitle(&subtitle),
                    artist_browse_id: None,
                    album: None,
                    album_browse_id: None,
                    duration_secs: extract_duration_from_subtitle(&subtitle),
                    duration_text: None,
                    thumbnail_url: thumb.clone(),
                    is_explicit: has_explicit_badge(card),
                    is_liked: None,
                    is_disliked: None,
                    local_audio_path: None,
                    local_thumb_path: None,
                    file_size_bytes: None,
                    audio_format: None,
                };
                if out.top_result.is_none() {
                    out.top_result = Some(ShelfItem::simple(
                        title,
                        subtitle,
                        thumb,
                        ShelfItemKind::Track(track.clone()),
                    ));
                }
                out.tracks.push(track);
            } else if let Some(bid) = browse_id {
                let page_type = card
                    .pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                    .or_else(|| card.pointer("/onTap/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let item = ShelfItem::simple(
                    title,
                    subtitle,
                    thumb,
                    if page_type.contains("ALBUM") || bid.starts_with("MPREb_") {
                        ShelfItemKind::Album {
                            browse_id: bid.to_string(),
                        }
                    } else if page_type.contains("ARTIST") || bid.starts_with("UC") {
                        ShelfItemKind::Artist {
                            browse_id: bid.to_string(),
                        }
                    } else {
                        ShelfItemKind::Playlist {
                            browse_id: bid.to_string(),
                            playlist_id: None,
                        }
                    },
                );
                if out.top_result.is_none() {
                    out.top_result = Some(item.clone());
                }
                match item.kind {
                    ShelfItemKind::Album { .. } => out.albums.push(item),
                    ShelfItemKind::Artist { .. } => out.artists.push(item),
                    _ => out.playlists.push(item),
                }
            } else if let Some(vid) = card
                .pointer("/buttons/0/buttonRenderer/command/watchEndpoint/videoId")
                .and_then(|v| v.as_str())
            {
                let track = Track {
                    video_id: vid.to_string(),
                    title: title.clone(),
                    artists: split_artists_from_subtitle(&subtitle),
                    artist_browse_id: None,
                    album: None,
                    album_browse_id: None,
                    duration_secs: extract_duration_from_subtitle(&subtitle),
                    duration_text: None,
                    thumbnail_url: thumb.clone(),
                    is_explicit: has_explicit_badge(card),
                    is_liked: None,
                    is_disliked: None,
                    local_audio_path: None,
                    local_thumb_path: None,
                    file_size_bytes: None,
                    audio_format: None,
                };
                if out.top_result.is_none() {
                    out.top_result = Some(ShelfItem::simple(
                        title,
                        subtitle,
                        thumb,
                        ShelfItemKind::Track(track.clone()),
                    ));
                }
                out.tracks.push(track);
            }

            // Secondary tracks nested inside top result card
            if let Some(contents) = card.get("contents").and_then(|c| c.as_array()) {
                for entry in contents {
                    if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                        push_search_list_item(&mut out, li, "");
                    }
                }
            }
        }

        // 2. Modern 2026 flat search items wrapped in `itemSectionRenderer`!
        if let Some(item_sec) = sec.get("itemSectionRenderer") {
            if let Some(contents) = item_sec.get("contents").and_then(|c| c.as_array()) {
                for entry in contents {
                    if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                        push_search_list_item(&mut out, li, "");
                    } else if let Some(shelf) = entry.get("musicShelfRenderer") {
                        let shelf_title = shelf
                            .get("title")
                            .map(extract_runs_text)
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if let Some(s_contents) = shelf.get("contents").and_then(|c| c.as_array()) {
                            for s_entry in s_contents {
                                if let Some(li) = s_entry.get("musicResponsiveListItemRenderer") {
                                    push_search_list_item(&mut out, li, &shelf_title);
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. Classic grouped search shelf (`musicShelfRenderer`)
        if let Some(shelf) = sec.get("musicShelfRenderer") {
            let shelf_title = shelf
                .get("title")
                .map(extract_runs_text)
                .unwrap_or_default()
                .to_ascii_lowercase();
            if let Some(contents) = shelf.get("contents").and_then(|c| c.as_array()) {
                for entry in contents {
                    if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                        push_search_list_item(&mut out, li, &shelf_title);
                    }
                }
            }
        }
    }

    out
}

/// Parse YouTube Music `music/get_search_suggestions` response into live query suggestions + rich items.
pub fn parse_search_suggestions(root: &Value, input: &str) -> crate::model::SearchSuggestions {
    let mut out = crate::model::SearchSuggestions {
        query: input.to_string(),
        queries: Vec::new(),
        items: Vec::new(),
    };

    let Some(sections) = root.get("contents").and_then(|v| v.as_array()) else {
        return out;
    };

    for sec in sections {
        let Some(items) = sec
            .pointer("/searchSuggestionsSectionRenderer/contents")
            .and_then(|v| v.as_array())
        else {
            continue;
        };

        for entry in items {
            if let Some(sr) = entry
                .get("searchSuggestionRenderer")
                .or_else(|| entry.get("historySuggestionRenderer"))
            {
                let q = sr
                    .pointer("/navigationEndpoint/searchEndpoint/query")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .or_else(|| sr.get("suggestion").map(extract_runs_text))
                    .unwrap_or_default();
                let q = q.trim().to_string();
                if !q.is_empty() && !out.queries.iter().any(|x| x.eq_ignore_ascii_case(&q)) {
                    out.queries.push(q);
                }
            } else if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                if let Some(track) = parse_responsive_list_track(li, None, None) {
                    let subtitle = li
                        .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text")
                        .map(extract_runs_text)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| track.artist_display());
                    out.items.push(ShelfItem::simple(
                        track.title.clone(),
                        subtitle,
                        track.thumbnail_url.clone(),
                        ShelfItemKind::Track(track),
                    ));
                } else if let Some(item) = parse_responsive_list_shelf_item(li) {
                    out.items.push(item);
                }
            }
        }
    }

    out
}

/// Extract a YouTube Music Innertube continuation token from either modern `continuationItemRenderer`
/// or classic `continuations[0].nextContinuationData.continuation`.
fn extract_continuation_token_from_items(items: &[Value]) -> Option<String> {
    for entry in items.iter().rev() {
        if let Some(tok) = entry
            .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
            .or_else(|| {
                entry.pointer(
                    "/continuationItemRenderer/continuationEndpoint/commandExecutorCommand/commands/0/continuationCommand/token",
                )
            })
            .and_then(|v| v.as_str())
        {
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }
    None
}

fn extract_continuation_token_from_node(node: &Value) -> Option<String> {
    if let Some(tok) = node
        .pointer("/continuations/0/nextContinuationData/continuation")
        .or_else(|| node.pointer("/continuations/0/reloadContinuationData/continuation"))
        .and_then(|v| v.as_str())
    {
        if !tok.is_empty() {
            return Some(tok.to_string());
        }
    }
    if let Some(items) = node.get("contents").and_then(|v| v.as_array()) {
        if let Some(tok) = extract_continuation_token_from_items(items) {
            return Some(tok);
        }
    }
    None
}

/// Parse a Playlist or Album browse response along with its optional next-page continuation token.
pub fn parse_playlist_detail_with_continuation(
    root: &Value,
    browse_id: &str,
) -> (PlaylistDetail, Option<String>) {
    // Support both two-column modern layout and single-column classic layout
    let header_modern = root.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer");
    let header_classic = root.pointer("/header/musicDetailHeaderRenderer");
    let header_editable = root.pointer("/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer")
        .or_else(|| root.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer"));

    let header = header_modern.or(header_editable).or(header_classic);

    let title = header
        .and_then(|h| h.get("title"))
        .map(extract_runs_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Playlist".to_string());

    let subtitle = header
        .and_then(|h| h.get("subtitle"))
        .map(extract_runs_text)
        .unwrap_or_default();

    let description = header
        .and_then(|h| {
            h.pointer("/description/musicDescriptionShelfRenderer/description")
                .or_else(|| h.get("description"))
        })
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());

    let thumbnail_url = header
        .and_then(|h| h.get("thumbnail"))
        .and_then(extract_best_thumbnail);

    let is_album = browse_id.starts_with("MPREb_")
        || subtitle.to_ascii_lowercase().starts_with("album")
        || subtitle.to_ascii_lowercase().starts_with("ep")
        || subtitle.to_ascii_lowercase().starts_with("single");

    // Extract Album/Playlist creator or artist name, browseId, and avatar from `straplineTextOne`
    let artist_name = header
        .and_then(|h| h.get("straplineTextOne"))
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());
    let artist_browse_id = header
        .and_then(|h| h.pointer("/straplineTextOne/runs/0/navigationEndpoint/browseEndpoint/browseId"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let artist_avatar_url = header
        .and_then(|h| h.get("straplineThumbnail"))
        .and_then(extract_best_thumbnail);

    let fallback_album = if is_album { Some(title.as_str()) } else { None };
    let fallback_thumb = thumbnail_url.as_deref();

    let mut tracks = Vec::new();
    let mut related_shelves = Vec::new();
    let mut continuation: Option<String> = None;

    let section_lists = [
        root.pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer"),
        root.pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer"),
    ];

    for sl_opt in section_lists {
        let Some(sl) = sl_opt else { continue };
        if let Some(sections) = sl.get("contents").and_then(|v| v.as_array()) {
            for sec in sections {
                let shelf = sec
                    .get("musicPlaylistShelfRenderer")
                    .or_else(|| sec.get("musicShelfRenderer"));
                if let Some(shelf) = shelf {
                    if let Some(items) = shelf.get("contents").and_then(|v| v.as_array()) {
                        for entry in items {
                            if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                                if let Some(mut track) =
                                    parse_responsive_list_track(li, fallback_album, fallback_thumb)
                                {
                                    if is_album && track.artists.is_empty() {
                                        if let Some(ref an) = artist_name {
                                            track.artists.push(an.clone());
                                        }
                                    }
                                    if track.artist_browse_id.is_none() {
                                        track.artist_browse_id = artist_browse_id.clone();
                                    }
                                    if is_album && track.album_browse_id.is_none() {
                                        track.album_browse_id = Some(browse_id.to_string());
                                    }
                                    tracks.push(track);
                                }
                            }
                        }
                    }
                    if continuation.is_none() {
                        continuation = extract_continuation_token_from_node(shelf);
                    }
                } else if sec.get("musicCarouselShelfRenderer").is_some() {
                    let mut ignored_cont = None;
                    related_shelves.extend(parse_section_shelves(
                        std::slice::from_ref(sec),
                        &mut ignored_cont,
                    ));
                }
            }
        }
    }

    (
        PlaylistDetail {
            browse_id: browse_id.to_string(),
            title,
            subtitle,
            description,
            thumbnail_url,
            local_thumb_path: None,
            tracks,
            is_album,
            artist_name,
            artist_browse_id,
            artist_avatar_url,
            related_shelves,
        },
        continuation,
    )
}

/// Parse a subsequent `browse` continuation response for a large playlist (>100 tracks).
pub fn parse_playlist_continuation(
    root: &Value,
    fallback_album: Option<&str>,
    fallback_thumb: Option<&str>,
) -> (Vec<Track>, Option<String>) {
    let mut tracks = Vec::new();
    let mut next_token: Option<String> = None;

    // 1. Modern WEB_REMIX format: `onResponseReceivedActions[].appendContinuationItemsAction.continuationItems`
    if let Some(actions) = root
        .get("onResponseReceivedActions")
        .and_then(|v| v.as_array())
    {
        for action in actions {
            if let Some(items) = action
                .pointer("/appendContinuationItemsAction/continuationItems")
                .and_then(|v| v.as_array())
            {
                for entry in items {
                    if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                        if let Some(track) =
                            parse_responsive_list_track(li, fallback_album, fallback_thumb)
                        {
                            tracks.push(track);
                        }
                    }
                }
                if next_token.is_none() {
                    next_token = extract_continuation_token_from_items(items);
                }
            }
        }
    }

    // 2. Classic WEB_REMIX format: `continuationContents.musicPlaylistShelfContinuation`
    if let Some(shelf) = root
        .pointer("/continuationContents/musicPlaylistShelfContinuation")
        .or_else(|| root.pointer("/continuationContents/musicShelfContinuation"))
    {
        if let Some(items) = shelf.get("contents").and_then(|v| v.as_array()) {
            for entry in items {
                if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                    if let Some(track) =
                        parse_responsive_list_track(li, fallback_album, fallback_thumb)
                    {
                        tracks.push(track);
                    }
                }
            }
        }
        if next_token.is_none() {
            next_token = extract_continuation_token_from_node(shelf);
        }
    }

    // 3. Section-list continuation fallback
    if let Some(sl) = root.pointer("/continuationContents/sectionListContinuation") {
        if let Some(sections) = sl.get("contents").and_then(|v| v.as_array()) {
            for sec in sections {
                if let Some(shelf) = sec
                    .get("musicPlaylistShelfRenderer")
                    .or_else(|| sec.get("musicShelfRenderer"))
                {
                    if let Some(items) = shelf.get("contents").and_then(|v| v.as_array()) {
                        for entry in items {
                            if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                                if let Some(track) =
                                    parse_responsive_list_track(li, fallback_album, fallback_thumb)
                                {
                                    tracks.push(track);
                                }
                            }
                        }
                    }
                    if next_token.is_none() {
                        next_token = extract_continuation_token_from_node(shelf);
                    }
                }
            }
        }
    }

    (tracks, next_token)
}

/// Parse Up Next / Radio `next` endpoint response into a list of tracks.
pub fn parse_next_queue(root: &Value) -> Vec<Track> {
    let mut tracks = Vec::new();
    let contents = root
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents")
        .and_then(|v| v.as_array());

    let Some(contents) = contents else {
        return tracks;
    };

    for entry in contents {
        let Some(item) = entry
            .get("playlistPanelVideoRenderer")
            .or_else(|| entry.pointer("/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer"))
        else {
            continue;
        };

        let Some(video_id) = item.get("videoId").and_then(|v| v.as_str()) else {
            continue;
        };
        let title = item
            .get("title")
            .map(extract_runs_text)
            .unwrap_or_else(|| "Unknown Track".to_string());
        let long_byline = item
            .get("longBylineText")
            .or_else(|| item.get("shortBylineText"))
            .map(extract_runs_text)
            .unwrap_or_default();
        let duration_text = item
            .get("lengthText")
            .map(extract_runs_text)
            .filter(|s| !s.is_empty());
        let duration_secs = duration_text.as_deref().and_then(parse_duration_text);
        let thumbnail_url = item.get("thumbnail").and_then(extract_best_thumbnail);

        tracks.push(Track {
            video_id: video_id.to_string(),
            title,
            artists: split_artists_from_subtitle(&long_byline),
            artist_browse_id: None,
            album: None,
            album_browse_id: None,
            duration_secs,
            duration_text,
            thumbnail_url,
            is_explicit: has_explicit_badge(item),
            is_liked: None,
            is_disliked: None,
            local_audio_path: None,
            local_thumb_path: None,
            file_size_bytes: None,
            audio_format: None,
        });
    }

    tracks
}

/// Parse user playlists grid (`FEmusic_liked_playlists`).
pub fn parse_library_playlists(root: &Value) -> Vec<ShelfItem> {
    let mut items = Vec::new();
    let sections = root
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(|v| v.as_array());

    let Some(sections) = sections else {
        return items;
    };

    for sec in sections {
        if let Some(grid) = sec.pointer("/gridRenderer/items").and_then(|v| v.as_array()) {
            for entry in grid {
                if let Some(two_row) = entry.get("musicTwoRowItemRenderer") {
                    if let Some(item) = parse_two_row_item(two_row) {
                        items.push(item);
                    }
                }
            }
        }
        if let Some(shelf_items) = sec
            .pointer("/musicShelfRenderer/contents")
            .and_then(|v| v.as_array())
        {
            for entry in shelf_items {
                if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                    if let Some(item) = parse_responsive_list_shelf_item(li) {
                        items.push(item);
                    }
                }
            }
        }
    }

    items
}

/// Parse listening history (`FEmusic_history`).
pub fn parse_history_tracks(root: &Value) -> Vec<Track> {
    let mut tracks = Vec::new();
    let sections = root
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(|v| v.as_array());
    let Some(sections) = sections else {
        return tracks;
    };
    for sec in sections {
        if let Some(contents) = sec
            .pointer("/musicShelfRenderer/contents")
            .and_then(|v| v.as_array())
        {
            for entry in contents {
                if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                    if let Some(track) = parse_responsive_list_track(li, None, None) {
                        tracks.push(track);
                    }
                }
            }
        }
    }
    tracks
}

/// Parse `account/account_menu` response to confirm signed-in user identity.
pub fn parse_account_info(root: &Value, auth_user_index: u8) -> Option<AccountInfo> {
    let header = root
        .pointer("/actions/0/openPopupAction/popup/multiPageMenuRenderer/header/activeAccountHeaderRenderer")?;

    let name = header
        .get("accountName")
        .map(extract_runs_text)
        .filter(|s| !s.is_empty())?;
    let handle = header
        .get("channelHandle")
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());
    let email = header
        .get("email")
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());
    let avatar_url = header.get("accountPhoto").and_then(extract_best_thumbnail);

    Some(AccountInfo {
        name,
        handle,
        email,
        avatar_url,
        auth_user_index,
    })
}

fn has_explicit_badge(item: &Value) -> bool {
    item.get("badges")
        .and_then(|b| b.as_array())
        .map(|arr| {
            arr.iter().any(|badge| {
                badge
                    .pointer("/musicInlineBadgeRenderer/icon/iconType")
                    .and_then(|v| v.as_str())
                    == Some("MUSIC_EXPLICIT_BADGE")
            })
        })
        .unwrap_or(false)
}

fn split_artists_from_subtitle(subtitle: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in subtitle.split(['•', '·']) {
        let p = part.trim();
        if p.is_empty() || is_noise_label(p) || parse_duration_text(p).is_some() {
            continue;
        }
        if p.ends_with("plays") || p.ends_with("views") || p.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        out.push(p.to_string());
        if out.len() >= 2 {
            break;
        }
    }
    out
}

fn extract_duration_from_subtitle(subtitle: &str) -> Option<u64> {
    for part in subtitle.split(['•', '·']) {
        if let Some(secs) = parse_duration_text(part.trim()) {
            return Some(secs);
        }
    }
    None
}

fn is_noise_label(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "song" | "video" | "album" | "ep" | "single" | "playlist" | "artist" | "podcast" | "episode"
    )
}

/// Parse a full desktop YouTube Music Artist / Profile page (`UC...` / `MPLA...`).
pub fn parse_artist_detail(root: &Value, browse_id: &str) -> ArtistDetail {
    let header = root
        .pointer("/header/musicImmersiveHeaderRenderer")
        .or_else(|| root.pointer("/header/musicVisualHeaderRenderer"))
        .or_else(|| root.pointer("/header/musicHeaderRenderer"));

    let name = header
        .and_then(|h| h.get("title"))
        .map(extract_runs_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Artist".to_string());

    let subtitle = header
        .and_then(|h| {
            h.get("monthlyListenerCount")
                .or_else(|| h.get("subtitle"))
        })
        .map(extract_runs_text)
        .unwrap_or_default();

    let description = header
        .and_then(|h| h.get("description"))
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());

    let banner_url = header
        .and_then(|h| h.get("thumbnail"))
        .and_then(extract_raw_best_thumbnail);

    let avatar_url = header
        .and_then(|h| h.get("foregroundThumbnail").or_else(|| h.get("thumbnail")))
        .and_then(extract_best_thumbnail);

    let sub_btn = header.and_then(|h| h.pointer("/subscriptionButton/subscribeButtonRenderer"));
    let channel_id = sub_btn
        .and_then(|b| b.get("channelId"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            if browse_id.starts_with("UC") {
                Some(browse_id.to_string())
            } else {
                None
            }
        });
    let subscribed = sub_btn
        .and_then(|b| b.get("subscribed"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let subscriber_count = sub_btn
        .and_then(|b| {
            b.get("shortSubscriberCountText")
                .or_else(|| b.get("longSubscriberCountText"))
                .or_else(|| b.get("subscriberCountText"))
        })
        .map(extract_runs_text)
        .filter(|s| !s.is_empty());

    let shuffle_playlist_id = header
        .and_then(|h| {
            h.pointer("/playButton/buttonRenderer/navigationEndpoint/watchEndpoint/playlistId")
                .or_else(|| {
                    h.pointer(
                        "/playButton/buttonRenderer/navigationEndpoint/watchPlaylistEndpoint/playlistId",
                    )
                })
        })
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let radio_playlist_id = header
        .and_then(|h| {
            h.pointer("/startRadioButton/buttonRenderer/navigationEndpoint/watchEndpoint/playlistId")
                .or_else(|| {
                    h.pointer(
                        "/startRadioButton/buttonRenderer/navigationEndpoint/watchPlaylistEndpoint/playlistId",
                    )
                })
        })
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let mut top_songs = Vec::new();
    let mut top_songs_browse_id = None;
    let mut shelves = Vec::new();

    if let Some(sections) = root
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(|v| v.as_array())
    {
        for sec in sections {
            if let Some(ms) = sec.get("musicShelfRenderer") {
                if top_songs.is_empty() {
                    if let Some(items) = ms.get("contents").and_then(|v| v.as_array()) {
                        for entry in items {
                            if let Some(li) = entry.get("musicResponsiveListItemRenderer") {
                                if let Some(mut tr) = parse_responsive_list_track(li, None, None) {
                                    if tr.artist_browse_id.is_none() {
                                        tr.artist_browse_id = Some(browse_id.to_string());
                                    }
                                    top_songs.push(tr);
                                }
                            }
                        }
                    }
                    top_songs_browse_id = ms
                        .pointer("/bottomEndpoint/browseEndpoint/browseId")
                        .or_else(|| ms.pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                }
            } else if sec.get("musicCarouselShelfRenderer").is_some()
                || sec.get("gridRenderer").is_some()
            {
                let mut ignored_cont = None;
                shelves.extend(parse_section_shelves(
                    std::slice::from_ref(sec),
                    &mut ignored_cont,
                ));
            }
        }
    }

    ArtistDetail {
        browse_id: browse_id.to_string(),
        name,
        subtitle,
        description,
        banner_url,
        avatar_url,
        channel_id,
        subscriber_count,
        subscribed,
        shuffle_playlist_id,
        radio_playlist_id,
        top_songs,
        top_songs_browse_id,
        shelves,
    }
}

/// Extract the `MPTRt_...` Related tab browseId from a YouTube Music `next` response.
pub fn parse_related_browse_id(root: &Value) -> Option<String> {
    let tabs = root
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
        .and_then(|v| v.as_array())?;

    for tab in tabs {
        let Some(tr) = tab.get("tabRenderer") else {
            continue;
        };
        if tr.get("unselectable").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let endpoint = tr.pointer("/endpoint/browseEndpoint");
        let browse_id = endpoint
            .and_then(|e| e.get("browseId"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let page_type = endpoint
            .and_then(|e| {
                e.pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            })
            .and_then(|v| v.as_str());
        let title = tr.get("title").and_then(|v| v.as_str()).unwrap_or("");

        if let Some(bid) = browse_id {
            if bid.starts_with("MPTRt")
                || page_type == Some("MUSIC_PAGE_TYPE_TRACK_RELATED")
                || title.eq_ignore_ascii_case("related")
            {
                return Some(bid.to_string());
            }
        }
    }
    None
}

/// Parse YouTube Music `browse` Related tab response (`You might also like`, `Recommended playlists`,
/// `Other performances`, `Similar artists`, `About the artist`).
pub fn parse_related_response(video_id: &str, root: &Value) -> Option<TrackRelated> {
    let sections = root
        .pointer("/contents/sectionListRenderer/contents")
        .or_else(|| {
            root.pointer(
                "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
            )
        })
        .and_then(|v| v.as_array())?;

    let mut ignored_cont = None;
    let shelves = parse_section_shelves(sections, &mut ignored_cont);
    let mut about_title = None;
    let mut about_description = None;
    let mut about_source = None;

    for sec in sections {
        if let Some(desc) = sec.get("musicDescriptionShelfRenderer") {
            about_title = desc
                .get("header")
                .map(extract_runs_text)
                .filter(|s| !s.is_empty());
            about_description = desc
                .get("description")
                .map(extract_runs_text)
                .filter(|s| !s.is_empty());
            about_source = desc
                .get("footer")
                .map(extract_runs_text)
                .filter(|s| !s.is_empty());
        }
    }

    if shelves.is_empty() && about_description.is_none() {
        return None;
    }

    Some(TrackRelated {
        video_id: video_id.to_string(),
        shelves,
        about_title,
        about_description,
        about_source,
    })
}

/// Extract the `MPLYt_...` lyrics browseId from a YouTube Music `next` response.
pub fn parse_lyrics_browse_id(root: &Value) -> Option<String> {
    let tabs = root
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
        .and_then(|v| v.as_array())?;

    for tab in tabs {
        let Some(tr) = tab.get("tabRenderer") else {
            continue;
        };
        if tr.get("unselectable").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let endpoint = tr.pointer("/endpoint/browseEndpoint");
        let browse_id = endpoint
            .and_then(|e| e.get("browseId"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let page_type = endpoint
            .and_then(|e| {
                e.pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            })
            .and_then(|v| v.as_str());
        let title = tr.get("title").and_then(|v| v.as_str()).unwrap_or("");

        if let Some(bid) = browse_id {
            if bid.starts_with("MPLYt")
                || page_type == Some("MUSIC_PAGE_TYPE_TRACK_LYRICS")
                || title.eq_ignore_ascii_case("lyrics")
            {
                return Some(bid.to_string());
            }
        }
    }
    None
}

/// Parse YouTube Music `browse` lyrics response (both synced timed lyrics and standard desktop plain lyrics).
pub fn parse_lyrics_response(video_id: &str, root: &Value) -> Option<TrackLyrics> {
    let mut synced_lines = Vec::new();
    let mut plain_text: Option<String> = None;
    let mut source: Option<String> = None;

    collect_lyrics_nodes(root, &mut synced_lines, &mut plain_text, &mut source);

    let out = TrackLyrics {
        video_id: video_id.to_string(),
        plain_text: plain_text.map(|s| s.replace("\r\n", "\n").trim().to_string()),
        synced_lines,
        source: source.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
    };
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn collect_lyrics_nodes(
    node: &Value,
    synced: &mut Vec<TimedLyricLine>,
    plain: &mut Option<String>,
    source: &mut Option<String>,
) {
    match node {
        Value::Object(map) => {
            // 1. Standard desktop music.youtube.com plain lyrics (`musicDescriptionShelfRenderer`)
            if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                if plain.is_none() {
                    if let Some(desc) = shelf.get("description") {
                        let txt = extract_runs_text(desc);
                        if !txt.trim().is_empty() {
                            *plain = Some(txt);
                        }
                    }
                }
                if source.is_none() {
                    if let Some(footer) = shelf.get("footer") {
                        let src = extract_runs_text(footer);
                        if !src.trim().is_empty() {
                            *source = Some(src);
                        }
                    }
                }
            }

            // 2. Timed / synced lyrics (`timedLyricsData` array)
            if synced.is_empty() {
                if let Some(arr) = map.get("timedLyricsData").and_then(|v| v.as_array()) {
                    for item in arr {
                        let line_txt = item
                            .get("lyricLine")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let start_ms = item
                            .pointer("/cueRange/startTimeMilliseconds")
                            .and_then(|v| {
                                v.as_u64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                            });
                        let end_ms = item
                            .pointer("/cueRange/endTimeMilliseconds")
                            .and_then(|v| {
                                v.as_u64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                            })
                            .unwrap_or(0);
                        if let Some(st) = start_ms {
                            if !line_txt.trim().is_empty() {
                                synced.push(TimedLyricLine {
                                    start_ms: st,
                                    end_ms,
                                    text: line_txt,
                                });
                            }
                        }
                    }
                }
            }

            // Optional sourceMessage on timedLyricsModel
            if source.is_none() {
                if let Some(sm) = map.get("sourceMessage").and_then(|v| v.as_str()) {
                    if !sm.trim().is_empty() {
                        *source = Some(sm.to_string());
                    }
                }
            }

            for v in map.values() {
                collect_lyrics_nodes(v, synced, plain, source);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_lyrics_nodes(v, synced, plain, source);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod lyrics_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_plain_and_synced_ytm_lyrics() {
        let next = json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                { "tabRenderer": { "title": "Up next" } },
                                {
                                    "tabRenderer": {
                                        "title": "Lyrics",
                                        "endpoint": {
                                            "browseEndpoint": {
                                                "browseId": "MPLYt_test123"
                                            }
                                        }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });
        assert_eq!(parse_lyrics_browse_id(&next).as_deref(), Some("MPLYt_test123"));

        let browse = json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [{
                        "musicDescriptionShelfRenderer": {
                            "description": { "runs": [{ "text": "Line 1\nLine 2\n\nChorus" }] },
                            "footer": { "runs": [{ "text": "Source: Musixmatch" }] }
                        }
                    }]
                }
            }
        });
        let parsed = parse_lyrics_response("vid1", &browse).unwrap();
        assert_eq!(parsed.plain_text.as_deref(), Some("Line 1\nLine 2\n\nChorus"));
        assert_eq!(parsed.source.as_deref(), Some("Source: Musixmatch"));
    }
}
