use super::{ArtSource, Platform, epic, format_playtime, steam, vdf};
use std::path::PathBuf;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "glaze-games-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn vdf_parses_escapes_nesting_comments_and_rejects_truncated_input() {
    let doc = "\u{FEFF}// Steam sample\n\"Root\"\n{\n\t\"path\"\t\t\"C:\\\\Program Files\\\\Steam\"\n\t\"quote\"\t\t\"Say \\\"Hi\\\"\\nNext\\tTab\"\n\t\"nested\" [$WIN32]\n\t{\n\t\t\"Deep\"\n\t\t{\n\t\t\t\"Key\"\t\"42\"\n\t\t}\n\t}\n\tunquoted_key\tunquoted_val\n}\n";
    let root = vdf::parse(doc).unwrap();
    let r = root.get("root").unwrap();
    assert_eq!(r.get("path").unwrap().as_str(), Some(r"C:\Program Files\Steam"));
    assert_eq!(r.get("quote").unwrap().as_str(), Some("Say \"Hi\"\nNext\tTab"));
    assert_eq!(r.path(&["nested", "deep", "key"]).unwrap().as_u64(), Some(42));
    assert_eq!(r.get("unquoted_key").unwrap().as_str(), Some("unquoted_val"));

    // Truncated / malformed inputs must fail cleanly without panicking.
    for bad in [
        "\"AppState\" { \"name\" \"unterminated",
        "\"AppState\" { \"name\" \"ok\"",
        "\"AppState\" { \"dangling\" \"abc\\",
        "\"AppState\" { \"orphan_key\" }",
        "\"AppState\" { \"orphan_key\"",
        "}",
    ] {
        assert!(vdf::parse(bad).is_err(), "expected error for {bad:?}");
    }
}

#[test]
fn localconfig_extractor_reads_only_apps_and_skips_friends_and_sessions() {
    let text = r#"
"UserLocalConfigStore"
{
    "friends"
    {
        "PersonaName" "SecretFriend"
        "76561198000000001" { "name" "ShouldNotBeRead" }
    }
    "WebStorage"
    {
        "AuthToken" "do-not-retain"
    }
    "Software"
    {
        "Valve"
        {
            "Steam"
            {
                "apps"
                {
                    "730"
                    {
                        "LastPlayed" "1796592132"
                        "Playtime" "9318"
                        "cloud" { "last_sync_state" "synchronized" }
                    }
                    "1145360"
                    {
                        "LastPlayed" "1790000000"
                        "Playtime" "420"
                    }
                    "notanumber"
                    {
                        "LastPlayed" "1"
                    }
                }
            }
        }
    }
}
"#;
    let apps = vdf::parse_localconfig_apps(text).unwrap();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].0, "730");
    assert_eq!(apps[0].1.last_played, 1_796_592_132);
    assert_eq!(apps[0].1.playtime_minutes, 9318);
    assert_eq!(apps[1].0, "1145360");
    assert_eq!(apps[1].1.playtime_minutes, 420);

    assert!(vdf::parse_localconfig_apps("\"UserLocalConfigStore\" { \"Software\" {").is_err());
}

#[test]
fn steam_scans_two_libraries_on_two_drives_updates_playtime_art_and_drops_broken_manifest() {
    let base = temp_dir("two-drives");
    let drive_c = base.join("drive_c_steam");
    let drive_e = base.join("drive_e_library");
    std::fs::create_dir_all(drive_c.join("steamapps")).unwrap();
    std::fs::create_dir_all(drive_e.join("steamapps")).unwrap();
    std::fs::create_dir_all(drive_c.join("userdata/1618161261/config")).unwrap();
    std::fs::create_dir_all(drive_c.join("appcache/librarycache/730")).unwrap();
    std::fs::create_dir_all(drive_c.join("appcache/librarycache/1145360/deadbeef01")).unwrap();

    let lib_vdf = format!(
        "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
        drive_c.display().to_string().replace('\\', "\\\\"),
        drive_e.display().to_string().replace('\\', "\\\\"),
    );
    std::fs::write(drive_c.join("steamapps/libraryfolders.vdf"), lib_vdf).unwrap();

    // Library 1: Steamworks Common Redistributables (must be skipped) + updating game + broken ACF.
    std::fs::write(
        drive_c.join("steamapps/appmanifest_228980.acf"),
        r#""AppState" { "appid" "228980" "name" "Steamworks Common Redistributables" "StateFlags" "4" "BytesToDownload" "25230320" "BytesDownloaded" "0" }"#,
    )
    .unwrap();
    std::fs::write(
        drive_c.join("steamapps/appmanifest_730.acf"),
        r#"
"AppState"
{
    "appid" "730"
    "name" "Counter-Strike 2"
    "StateFlags" "1049604"
    "LastPlayed" "1796592000"
    "LastOwner" "76561199578426989"
    "SizeOnDisk" "71821851173"
    "BytesToDownload" "1000"
    "BytesDownloaded" "420"
}
"#,
    )
    .unwrap();
    std::fs::write(
        drive_c.join("steamapps/appmanifest_999.acf"),
        "\"AppState\" { \"appid\" \"999\" \"name\" \"Broken",
    )
    .unwrap();

    // Library 2 (second drive): fully installed game with leftover BytesToDownload (must NOT show updating).
    std::fs::write(
        drive_e.join("steamapps/appmanifest_1145360.acf"),
        r#"
"AppState"
{
    "appid" "1145360"
    "name" "Hades"
    "StateFlags" "4"
    "LastPlayed" "1795000000"
    "LastOwner" "76561199578426989"
    "BytesToDownload" "50000"
    "BytesDownloaded" "0"
}
"#,
    )
    .unwrap();
    // Third game with legacy flat art layout.
    std::fs::write(
        drive_e.join("steamapps/appmanifest_620.acf"),
        r#""AppState" { "appid" "620" "name" "Portal 2" "StateFlags" "4" "LastPlayed" "1790000000" }"#,
    )
    .unwrap();

    // Playtime from userdata/<account_id>/config/localconfig.vdf.
    std::fs::write(
        drive_c.join("userdata/1618161261/config/localconfig.vdf"),
        r#"
"UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "apps" {
    "730" { "LastPlayed" "1796592132" "Playtime" "9318" }
    "1145360" { "LastPlayed" "1795500000" "Playtime" "185" }
} } } } }
"#,
    )
    .unwrap();

    // Art in all three layouts: per-app folder, hash subfolder, and flat.
    let cs_cover = drive_c.join("appcache/librarycache/730/library_600x900.jpg");
    let cs_icon = drive_c.join("appcache/librarycache/730/8dbc71957312bbd3baea65848b545be9eae2a355.jpg");
    let hades_capsule = drive_c.join("appcache/librarycache/1145360/deadbeef01/library_capsule.jpg");
    let hades_header = drive_c.join("appcache/librarycache/1145360/deadbeef01/header.jpg");
    let portal_flat = drive_c.join("appcache/librarycache/620_library_600x900.jpg");
    for f in [&cs_cover, &cs_icon, &hades_capsule, &hades_header, &portal_flat] {
        std::fs::write(f, b"jpg").unwrap();
    }

    let scan = steam::scan_root(&drive_c, Some(1145360), true);
    assert!(scan.library.installed);
    assert_eq!(scan.library.games.len(), 3, "redistributable and broken acf dropped");

    // Running game sorts first (Hades), then by last_played (CS2, Portal 2).
    assert_eq!(scan.library.games[0].id, "1145360");
    assert!(scan.library.games[0].running);
    assert!(scan.library.games[0].update.is_none(), "StateFlags=4 is not updating");
    assert_eq!(scan.library.games[0].playtime_minutes, 185);
    assert_eq!(scan.library.games[0].last_played, 1_795_500_000);
    assert_eq!(scan.library.games[0].cover_art, Some(ArtSource::Local(hades_capsule)));
    assert_eq!(scan.library.games[0].wide_art, Some(ArtSource::Local(hades_header)));
    assert_eq!(scan.library.games[0].launch_url, "steam://rungameid/1145360");

    assert_eq!(scan.library.games[1].id, "730");
    assert!(!scan.library.games[1].running);
    let upd = scan.library.games[1].update.as_ref().expect("CS2 is downloading");
    assert_eq!(upd.bytes_done, 420);
    assert_eq!(upd.bytes_total, 1000);
    assert_eq!(upd.label, "Updating · 42%");
    assert_eq!(scan.library.games[1].playtime_minutes, 9318);
    assert_eq!(scan.library.games[1].icon_path, Some(cs_icon));
    assert_eq!(scan.library.games[1].cover_art, Some(ArtSource::Local(cs_cover)));

    assert_eq!(scan.library.games[2].id, "620");
    assert_eq!(scan.library.games[2].cover_art, Some(ArtSource::Local(portal_flat)));
    assert_eq!(scan.watch_dirs.len(), 3, "both steamapps dirs + userdata config dir");

    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn epic_manifests_keep_complete_games_and_skip_dlc_incomplete_and_broken_files() {
    let dir = temp_dir("epic-manifests");
    // Valid base game
    std::fs::write(
        dir.join("alan-wake-2.item"),
        r#"{
            "AppName": "AlanWake2",
            "DisplayName": "Alan Wake 2",
            "MainGameAppName": "AlanWake2",
            "CatalogNamespace": "c4763f236d08423eb47b4c3008779c84",
            "CatalogItemId": "1a2b3c4d",
            "InstallSize": 95000000000,
            "bIsIncompleteInstall": false,
            "bIsApplication": true,
            "AppCategories": ["games", "applications"]
        }"#,
    )
    .unwrap();
    // DLC (MainGameAppName != AppName) -> must be skipped
    std::fs::write(
        dir.join("alan-wake-2-dlc.item"),
        r#"{
            "AppName": "AlanWake2NightSprings",
            "DisplayName": "Alan Wake 2: Night Springs",
            "MainGameAppName": "AlanWake2",
            "bIsIncompleteInstall": false,
            "bIsApplication": true,
            "AppCategories": ["addons"]
        }"#,
    )
    .unwrap();
    // Incomplete install -> must be skipped
    std::fs::write(
        dir.join("fortnite-partial.item"),
        r#"{
            "AppName": "Fortnite",
            "DisplayName": "Fortnite",
            "MainGameAppName": "Fortnite",
            "bIsIncompleteInstall": true,
            "bIsApplication": true,
            "AppCategories": ["games"]
        }"#,
    )
    .unwrap();
    // Corrupt JSON -> dropped cleanly without breaking the rest
    std::fs::write(dir.join("broken.item"), "{ not valid json").unwrap();
    // Non-application engine entry -> skipped
    std::fs::write(
        dir.join("ue5.item"),
        r#"{
            "AppName": "UE_5.4",
            "DisplayName": "Unreal Engine 5.4",
            "MainGameAppName": "UE_5.4",
            "bIsIncompleteInstall": false,
            "bIsApplication": true,
            "AppCategories": ["engines"]
        }"#,
    )
    .unwrap();

    let lib = epic::scan_manifests(&dir, true);
    assert!(lib.installed);
    assert_eq!(lib.games.len(), 1);
    let game = &lib.games[0];
    assert_eq!(game.platform, Platform::Epic);
    assert_eq!(game.name, "Alan Wake 2");
    assert_eq!(
        game.launch_url,
        "com.epicgames.launcher://apps/c4763f236d08423eb47b4c3008779c84%3A1a2b3c4d%3AAlanWake2?action=launch&silent=true"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn epic_free_games_parser_filters_active_free_offers_and_caches_to_disk() {
    // Saved sample modeled directly on Epic's public freeGamesPromotions response.
    let sample = r#"{
      "data": {
        "Catalog": {
          "searchStore": {
            "elements": [
              {
                "id": "offer-active-1",
                "title": "Celeste",
                "productSlug": "celeste/home",
                "catalogNs": {
                  "mappings": [
                    { "pageSlug": "celeste", "pageType": "productHome" }
                  ]
                },
                "keyImages": [
                  { "type": "OfferImageWide", "url": "https://cdn1.epicgames.com/celeste-wide.jpg" },
                  { "type": "OfferImageTall", "url": "https://cdn1.epicgames.com/celeste-tall.jpg" }
                ],
                "price": { "totalPrice": { "discountPrice": 0, "originalPrice": 1999 } },
                "promotions": {
                  "promotionalOffers": [
                    {
                      "promotionalOffers": [
                        {
                          "startDate": "2026-12-17T16:00:00.000Z",
                          "endDate": "2026-12-24T16:00:00.000Z",
                          "discountSetting": { "discountType": "PERCENTAGE", "discountPercentage": 0 }
                        }
                      ]
                    }
                  ],
                  "upcomingPromotionalOffers": []
                }
              },
              {
                "id": "offer-upcoming",
                "title": "Next Week Mystery",
                "productSlug": "mystery",
                "keyImages": [],
                "price": { "totalPrice": { "discountPrice": 2999, "originalPrice": 2999 } },
                "promotions": {
                  "promotionalOffers": [],
                  "upcomingPromotionalOffers": [
                    {
                      "promotionalOffers": [
                        {
                          "startDate": "2026-12-24T16:00:00.000Z",
                          "endDate": "2026-12-31T16:00:00.000Z",
                          "discountSetting": { "discountType": "PERCENTAGE", "discountPercentage": 0 }
                        }
                      ]
                    }
                  ]
                }
              },
              {
                "id": "offer-paid-discount",
                "title": "Half Off Game",
                "productSlug": "half-off",
                "keyImages": [
                  { "type": "OfferImageWide", "url": "http://insecure.example.com/img.jpg" }
                ],
                "price": { "totalPrice": { "discountPrice": 999, "originalPrice": 1999 } },
                "promotions": {
                  "promotionalOffers": [
                    {
                      "promotionalOffers": [
                        {
                          "startDate": "2026-12-17T16:00:00.000Z",
                          "endDate": "2026-12-24T16:00:00.000Z",
                          "discountSetting": { "discountType": "PERCENTAGE", "discountPercentage": 50 }
                        }
                      ]
                    }
                  ]
                }
              },
              {
                "id": "offer-active-2",
                "title": "Hollow Knight",
                "urlSlug": "hollow-knight",
                "keyImages": [
                  { "type": "Thumbnail", "url": "https://cdn1.epicgames.com/hk-thumb.jpg" }
                ],
                "price": { "totalPrice": { "discountPrice": 0, "originalPrice": 1499 } },
                "promotions": {
                  "promotionalOffers": [
                    {
                      "promotionalOffers": [
                        {
                          "startDate": "2026-12-17T16:00:00.000Z",
                          "endDate": "2026-12-24T16:00:00.000Z",
                          "discountSetting": { "discountType": "PERCENTAGE", "discountPercentage": 0 }
                        }
                      ]
                    }
                  ]
                }
              }
            ]
          }
        }
      }
    }"#;

    // 2026-12-21T12:00:00Z
    let now_ms = chrono::DateTime::parse_from_rfc3339("2026-12-21T12:00:00Z")
        .unwrap()
        .timestamp_millis();
    let free = epic::parse_free_games(sample, now_ms).unwrap();
    assert_eq!(free.len(), 2);
    assert_eq!(free[0].title, "Celeste");
    assert_eq!(free[0].store_url, "https://store.epicgames.com/p/celeste");
    assert_eq!(
        free[0].wide_art,
        Some(ArtSource::Remote("https://cdn1.epicgames.com/celeste-wide.jpg".into()))
    );
    assert_eq!(
        free[0].cover_art,
        Some(ArtSource::Remote("https://cdn1.epicgames.com/celeste-tall.jpg".into()))
    );
    assert_eq!(free[1].title, "Hollow Knight");
    assert_eq!(free[1].store_url, "https://store.epicgames.com/p/hollow-knight");

    // Disk cache round-trip and expiry calculation.
    let dir = temp_dir("epic-cache");
    let cache_file = dir.join("epic-free-games.json");
    let expires_at_ms = epic::compute_expiry(now_ms, &free);
    let cache = epic::FreeGamesCache {
        fetched_at_ms: now_ms,
        expires_at_ms,
        games: free.clone(),
    };
    assert!(cache.is_fresh(now_ms + 60_000));
    assert!(!cache.is_fresh(expires_at_ms + 1));
    epic::save_free_games_cache(&cache_file, &cache).unwrap();
    let loaded = epic::load_free_games_cache(&cache_file).unwrap();
    assert_eq!(loaded, cache);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn playtime_formats_concisely() {
    assert_eq!(format_playtime(0), "");
    assert_eq!(format_playtime(42), "42m");
    assert_eq!(format_playtime(95), "1.5h");
    assert_eq!(format_playtime(120), "2h");
    assert_eq!(format_playtime(9318), "155h");
}

#[test]
fn read_only_check_of_local_steam_installation_if_present() {
    let (root, running) = steam::read_registry();
    if let Some(root) = root {
        let scan = steam::scan_root(&root, running, true);
        assert!(scan.library.installed);
        for game in &scan.library.games {
            assert!(game.launch_url.starts_with("steam://rungameid/"));
            assert!(!game.name.is_empty());
            assert_ne!(game.id, "228980");
        }
    }
}
