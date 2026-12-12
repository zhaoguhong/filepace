# Native desktop verification

## Release candidate 0.20.0-rc.1 · 2026-12-12

On Apple Silicon, 210 workspace tests and both standalone exporter tests passed. The graphical smoke run used temporary files and simulated assistant replies. The app copied from the local DMG opened twice with a temporary profile. Both launches restored two windows, four tabs, the active pane and the assistant preferences. The sample files were unchanged.

For results on the exact release commit, see the [desktop workflow](https://github.com/zhaoguhong/filepace/actions/workflows/desktop.yml). The manual installer run includes a Windows standard-user installation, native window launch and uninstall. The table below records the earlier local review.

## Development build review · 2026-12-12

Tested `0.15.0-dev` on Apple Silicon with macOS 15.6.1 and Rust 1.100.1. The table covers this review. The scenarios below also include earlier checks of the native branch. See [remaining platform checks](#remaining-coverage-and-feature-limits) before publishing a stable build.

| Area | Verified locally |
| --- | --- |
| Workspace | 140 application tests, 43 engine unit tests and 27 file operation integration tests passed with both default features and `ui-smoke`. These configurations run substantially the same tests. |
| Optional checks | Three optimized benchmarks, the no-message CLI check and both [standalone exporter](../migration/README.md) tests passed separately. The exporter was never launched against user data. |
| Static checks | Formatting and Clippy passed for the workspace and exporter. Workspace Clippy covered all targets with default features and `ui-smoke` on macOS and the Windows GNU cross-target. |
| Desktop | The full native smoke run completed with 113 Metal captures. Fixtures used temporary files, independent pane selections and simulated assistant replies. |
| Packaging | Built the arm64 release, mounted its DMG read-only, compared the app and license files and verified the ad hoc signature. The extracted app opened twice with a temporary profile. |
| Windows | NSIS 3.13 compiled the per-user installer script with a sample payload and warnings treated as errors. A Windows MSVC build and real installation are still required. |
| Automation | Checked workflow syntax, remote action tags, shell syntax and the source archive layout. The local review does not exercise GitHub-hosted runners or production signing. |

### Regression checks

- **Saved layouts.** Original single-pane and split data now use the same decoder in saved layouts and open windows. The fixture kept the tab order, active tab, history, right pane focus, split ratio, frame and grid size. Loading left the original bytes unchanged. Saving and reopening preserved the decoded layouts.
- **Assistant state.** A draft started before discovery survived connecting. A partially typed `@` reference survived switching away and back. The sender checked the visible list again even for a single item. A tab change triggered a fresh read, so the graphical test waited for the listing to finish before sending. A changed or stale selection still blocked a retry.
- **Update verification.** Tests use a dedicated key for signature checks. They cover platform and asset matching, the native version floor, invalid keys, corruption and replay. The app and the offline signing script now read the same [public key](../packaging/update.pub).
- **Local upgrade.** Verified the signed arm64 bundle against a read-only DMG mount. Two isolated launches opened two windows with a split pane and a legacy single-pane session. Four tab paths, pane focus, assistant settings and sample files were preserved. Verified the extracted backup, waited for normal exit and release of the profile lock, then swapped the staged and installed apps. The new process opened a visible window from the installed path, acquired the original profile lock and left the saved profile byte-for-byte intact at startup.

## Assistant connections and file context

- **Connections.** Fixture executables covered discovery of all 12 products, alternate command names, separate Codex and Claude Code adapters, explicit paths and missing overrides. Protocol tests exercised model selection, streaming, cancellation and denial of file and terminal requests. A separate no-message check opened a temporary read-only thread with the installed Codex CLI and returned nine models. Claude Code reported a logged-in session. Live checks sent no questions or file lists. Other products and generated replies were tested with fixtures.
- **Conversation and file context.** The native window exercised assistant settings, an `@` reference, separate drafts, switching connections, losing and restoring a connection, reopening a conversation, excluding history and regenerating a reply. A stale selection stopped a retry. The report tests checked the information shared from disk usage, duplicate groups and pane comparisons. Returning to a report restored the original results and filters.
- **File operations.** A 126-file fixture kept 20 metadata rows in the request and generated all 126 target names locally. Tests covered changing the selection or sort order, malformed responses, duplicate group membership and restoring the selection after reviewing groups. A simulated folder-picker result opened the group move review. Separate engine tests checked the source and destination contents after a move and rejected a replacement source. The search preview resolved the previous calendar month across a year boundary without running the search. Filter tests included both date endpoints and the strict size threshold.

## Browsing, transfers and recovery

- **Cut, copy and move.** Tests replace a cut source before pasting, after queueing and after a previous paste in another window. They check the bytes at each location. A separate macOS probe used a private named pasteboard in a temporary build. It checked rejected stale and repeated cuts and a regular copy. Same-folder copies of files and folders use exclusive numbered targets. Overlapping source and target trees are rejected.
- **Directories and sessions.** Tests cover a data-ready signal without polling, shared reads, independent sorting and selection, deferring and cancelling Select All, retrying a failed refresh without stale rows, and restoring a cancelled inline filter. A 10,000-change batch and simultaneous name swaps retain the original path mapping. Tests also cover saving while a write is in flight, restoring an off-screen frame, and importing legacy single-pane and split sessions.
- **Two windows.** In a 780 × 500 second window, a simulated drag to a different same-name folder showed its destination. Escape cancelled it. A second drop raised a conflict only in that window. The test skipped the file and checked both copies. A rename and undo in the first window updated the other window’s nested folder, inactive tab and persisted paths without changing either selection. Closing the origin while a reviewed copy awaited a decision transferred the prompt to the remaining window.
- **Task decisions.** The UI compared a 1 KiB source with an 8 KiB target. Escape backed out of a replacement warning and Skip preserved both files. The task reported one skipped item and zero files copied. Tests cover scoped regular-file conflict policies, partial progress, paged errors and a single eligible retry. The UI replaced a destination folder with a new one, checked refusal, restored the original folder and retried one file with a fresh decision.
- **Compare and inspect.** Tests compare equal-length, equal-timestamp files with differing contents, check both endpoints again before copying and protect unrelated files. The UI switched to byte comparison, selected differences, previewed a file, returned to the selection, checked the direction and copied with Keep Both. Duplicate reports cover SHA-256 grouping, optional byte verification, cancellation and read-only review. A simulated 10,000-item Trash listing filtered to 11 entries and selected only the 10 eligible entries.
- **Organize.** The desktop test extracted two ZIPs into a chosen pane and checked their original bytes and both outputs. It found a conflicting rename row, applied a text replacement and reviewed and undid the rename. Other checks cover prefix and suffix rules, extension preservation, stale undo rejection, saved layout and search edits, and retaining saved search fields.
- **Browsing and preview.** The UI navigated a sibling and child column, opened a text excerpt, displayed grid thumbnails, stepped between previews, turned a PDF page and showed a readable error for a large image. Tests cover bounds on decoded images, links, orientation and cache eviction. Further checks cover context menus, command search, Tab and Shift+Tab focus, matching path suffixes, and filenames that differ only by a number or a grapheme.

## Appearance, sidebar and settings

- **Appearance.** In a macOS GPUI window, selected each of the five themes in light and dark modes. Checked the saved preferences, active palette and unchanged file selection for all ten combinations. Changed the theme from a second 780 × 500 window and checked that both windows updated. Reviewed the settings thumbnails at that size. Contrast tests cover text, secondary labels and accent colors.
- **Volumes.** Read the startup disk's capacity on macOS. In a separate test profile with simulated volumes, checked that 384 GB used out of 512 GB filled 75% of the track within one pixel. Hovering showed the path, used space, percentage, available space and total. Checked duplicate names and eject controls. Unit tests cover empty, full and invalid capacity values. Remote volumes skip the capacity lookup.
- **Profiles.** Checked startup with old session files, preferences and an interrupted import. Filepace left them untouched and loaded only its native profile. Tested single-pane and split sessions, and checked that settings no longer offered an import action.
- **Sidebar interactions.** The macOS GPUI fixture used three temporary folders and simulated system pins. A secondary click outlined the requested shortcut. Delete and Space left the file selection untouched. Keyboard activation opened a new tab, and the other-pane command preserved the original selection. The fixture moved a favorite up, dragged it back, moved it between groups, created a destination group, rejected a duplicate name, renamed and reordered the group, cancelled deletion and then confirmed it. Removing a local shortcut left the sample file byte-for-byte intact.
- **System favorites.** Tested local hiding and restoration, manual ordering across a profile reload and reordered system snapshots, return to system order, and returning a grouped pin to Personal Favorites. The fixture cancelled both pin and unpin prompts. A second edit while the unpin prompt was open invalidated the pending change. Dropping a private shortcut outside a bookmark group left it private. No writes to real Finder favorites were requested by these tests.

## File icons and previews

- **Browsing.** Checked PNG, JPEG, HEIC, SVG and PDF thumbnails in Grid, List, compact rows, Columns and search. Resized the grid with the footer and keyboard, saved the per-tab size and retained selection. Turned content thumbnails off and on. Checked application icons against two distinct system applications. A temporary app bundle showed metadata on Space and its contents through the package command.
- **Cache and refresh.** The window test jumped between distant rows in a 640-image folder, checked the last image by pixel color, switched to List, replaced the image at the same path, refreshed and checked the new color. It verified that the other images were not all loaded. The per-window cache reserves up to 24 MiB for decoded thumbnails and 512 entries. That budget excludes the full preview, active decoders and GPU resources.
- **Reading.** Switched Markdown, CSV and JSON between display and source. Exercised long-document scrolling, reset on source change, DOCX text, separate XLSX worksheets and ordered PPTX text. Tests cover decoding, truncation, external references, links and read-only handling. Space showed the correct PDF page count. Tested fit, width, zoom, rapid reversal during a pending page turn, page rotation and a sparse 40 MiB PDF. Checked JPEG orientation, a padded 16 MiB image, alpha and invalid inputs.
- **Limits.** Image and PDF file size limits are 256 MiB and 512 MiB on macOS and 64 MiB each on Windows. Additional dimension, format and decoding limits apply. The text sample is at most 64 KiB. Markdown disables raw HTML, external image loading and active links. Office previews extract bounded text and cached values, without reproducing full layouts. At most eight visible worksheets or 40 slides are considered. Tables are limited to 80 rows, 16 columns and 256 characters per cell. Additional formats depend on installed system preview providers. The interactive Quick Look window was not exercised.

## Local measurements

Run `cargo test -p filepace --locked --release benchmark_ -- --ignored --nocapture --test-threads=1`. The directory benchmark creates 100,000 temporary files and checks that both panes share entry objects. Timings exclude fixture setup, thumbnail decoding, drawing and physical input. The first batch is sampled at 5 ms intervals.

| Operation | Pass 1 | Pass 2 | Pass 3 |
| --- | ---: | ---: | ---: |
| First nonempty batch | 6.65 ms | 6.36 ms | 6.31 ms |
| Both panes fully listed | 290.85 ms | 276.08 ms | 266.55 ms |
| Refresh | 299.88 ms | 286.41 ms | 291.19 ms |
| Select all in one pane | 19.02 ms | 18.09 ms | 20.66 ms |

A synthetic drag of 100,000 paths took 5.35–5.55 ms to evaluate a new destination. The next 1,000 updates at that destination took 0.55–0.56 ms in total. This measurement excludes platform drag handling and file transfer. Separate batches of 100, 500 and 1,000 tags took 31.37, 85.50 and 154.18 ms, including local metadata writes. The tests checked the catalog and file contents.

### Earlier instrumented builds

Separate instrumented copies of the native UI used the same disposable data and intervals. Each run entered 30 new folders containing 20 small text files each, waiting 215–367 ms before each navigation. The interval starts at `Action::Go` and ends as the first nonempty pane is constructed. The driver checked readiness about every 4 ms and requested a frame. Physical key presses, rendering completion and display latency are outside the measurement.

| Per independent process | Initial build | Optimized run 1 | Run 2 | Final run |
| --- | ---: | ---: | ---: | ---: |
| Median until pane construction | 91.84 ms | 4.28 ms | 5.23 ms | 5.29 ms |
| P95 until pane construction | 184.25 ms | 6.04 ms | 5.84 ms | 7.80 ms |
| RSS increase after 24 previews | 155.1 MiB | 41.3 MiB | 35.7 MiB | 42.3 MiB |

The optimized runs were taken at three points during UI refinements. Each opened and closed 24 different 1,000 × 800 PNGs, sampled process RSS with `ps` before the first preview and again two seconds after the last close. Initially GPUI retained all 24 cached assets. In the optimized probes none of the weak references to the previous render images could be upgraded after closing. RSS includes allocator, window and graphics resources. It does not isolate the cache or establish a long-term leak. Two separate 300-image runs also ended with zero tracked images still live. In the last run, RSS started at 116.4 MiB and measured 167.4, 167.9 and 171.2 MiB after 100, 200 and 300 images.

## Remaining coverage and feature limits

- macOS uses the legacy CoreServices shared list API. On the test Mac a standalone executable received an empty list, so only a packaged app connects to Finder. Locations filters Finder volume entries by the mounted set. The computer entry browses `/Volumes`. Network opens Finder’s Network application. Other virtual devices and Finder preferences may differ. Live Windows Quick Access and the macOS authorization flow still need hands-on checks.
- Physical cross-window gestures, modifier changes during a drag, exchanges with Finder or Explorer via the general clipboard, cross-volume moves on separate devices, live trash and restore, OS permission prompts and input methods need hands-on checks. The Quick Look entry and custom Windows terminal were not launched during this run. Windows OLE, Shell metadata and PDF tests still need execution on Windows.
- System indexes can return incomplete results. Full Scan stays on the same volume. Searches display at most 10,000 matches. Columns depend on pane width. Folder comparison covers the current level, with optional byte checks for ordinary files. Matching subdirectories are not recursively compared. Copying a selected folder includes its contents. Duplicate candidates use logical file sizes and SHA-256 with optional byte verification. Hard links and shared storage can reduce the space actually recoverable.
- Sidebar tag searches recheck local records and up to 20,000 index candidates. The supplemental check stops after 10,000 immediate children of the current folder or three seconds. Unindexed items outside that folder can be missing. The window test used a local fixture with live index queries disabled.
- No paid prompts were sent. Actual model replies, ACP agent behavior, provider logging and Windows process handling still need live verification. The group destination picker used a simulated result.
- Production-signed updates and the separate Windows settings exporter need further checks. Preview packages use local signing only. See [release checks](releases.md) before distribution.
