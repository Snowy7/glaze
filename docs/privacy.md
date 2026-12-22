# Glaze reports

Sharing starts off. Without a built-in project key, Glaze does not ask, collect, store or send reports. A dismissal postpones the question for 30 days. Share turns on both choices. In Studio's Privacy settings you can change usage and error reporting independently.

Glaze sends batches to PostHog over HTTPS. Every item has an `event` name in snake case and `properties` with the fields below plus `distinct_id` (random per installation after consent), `app_version`, `windows_build`, `$geoip_disable` (true) and `$process_person_profile` (false). The batch also contains the project's `api_key`. As with any HTTP request the receiver can see the network address. Glaze requests neither geographic enrichment nor a person profile.

| Event | Fields | Choice and meaning |
| --- | --- | --- |
| Install | upgrade | Usage. First shared version or a change from a previously shared version. |
| Heartbeat | features, widget_count, plugin_count | Usage. Once per UTC day on activity, with enabled feature categories and counts. |
| AppOpened | app | Usage. Files, Photos, Capture, Media, Tasks or Studio. |
| FeatureUsed | feature | Usage. A Glaze feature category. |
| Displays | display_count, displays, primary_index, gpu_vendor, gpu_model, moved_widgets, healed_widgets | Usage. Startup and display changes, including layout recovery counts. |
| Panic | process, message, location, thread, frames | Errors. Glaze process, filtered diagnostic words, Glaze source file and line, known worker name and up to eight Glaze symbols when available. |
| ChildRestarted | process | Errors. Supervised Glaze component restarted. |
| SurfaceFailed | surface, hresult | Errors. Glass, widget, bar or wallpaper and Windows result code. |
| DeviceLost | hresult | Errors. Wallpaper graphics device failure code. |
| PluginTrapped | plugin | Errors. Bundled plugin ID or third-party. |
| ConfigRejected | file, key_class | Errors. Settings category and kind of key, without the value. |
| WidgetHealth | hide_show_count, surface_recreation_count, z_order_fight_count, glass_flip_count, display_rebuild_count, window_seconds, display_count, cause | Errors. Counts of blinks, recreation, stacking problems, glass changes and display rebuilds over a window of time and the suspected cause. |

Each display contains `width`, `height`, `x`, `y` in desktop pixels, `scale_percent`, `refresh_millihz` (from the Windows integer Hz mode), `orientation` and `hdr`. The primary index is zero-based. The graphics model is the primary adapter's numeric device type, never a serial number. Unknown readings may be null. Panic locations contain `file` (relative Glaze source or external) and `line`. Feature categories are bars, widgets, wallpaper, Files, Photos, Capture, Media, Tasks, plugins, desktop menu and booby mode.

Reports exclude personal filenames and paths, account and computer names, network names, titles, other running apps, calendar and notification content, Discord, Steam and T3 content, wallpaper contents, keyboard input and the clipboard. Quotes and unknown words are removed from diagnostic text. Local application logs are separate and are never uploaded.

Core waits two minutes after startup, normally sends at most every 30 minutes, expedites crashes, backs off after failures and defers while a fullscreen app is foreground. There is no idle upload timer. The local queue and up to 20 recent delivered items share a 256 KiB limit under `%LOCALAPPDATA%\glaze\telemetry`. Old history is discarded first, then the oldest queued items. Turning off a category removes its records. Turning off both or using Delete my data removes the local reports and ID. Deletion cannot recall reports already transmitted. If sharing stays enabled the next report creates a new ID.

Reports never include anything you ask the optional [assistant](assistant.md), which has its own page on what it sends and to whom.
