# Filepace user guide

[Overview](../README.en.md) · [简体中文](guide.md)

[Everyday shortcuts](#everyday-shortcuts) · [Customize the sidebar and tags](#customize-the-sidebar-and-tags) · [Icons and file previews](#icons-and-file-previews) · [Organize and inspect files](#organize-and-inspect-files) · [Terminals](#terminals) · [AI assistant](#ai-assistant) · [Updates](#updates)

## Everyday shortcuts

| Action | macOS | Windows |
| --- | --- | --- |
| Switch between one and two panes | F6 | F6 |
| Switch pane focus | Tab | Tab |
| Open a new tab or window | Command+T or Command+N | Ctrl+T or Ctrl+N |
| Next or previous tab | Control+Tab or Control+Shift+Tab | Ctrl+Tab or Ctrl+Shift+Tab |
| Toggle hidden files | Shift+Command+. | Ctrl+. |
| Enter a folder path | Shift+Command+G or Command+L | Ctrl+L or Alt+D |
| Go back or forward in the active tab | Mouse side buttons or Command+[ and Command+] | Mouse side buttons or Alt+← and Alt+→ |
| Go up one level | Command+↑ | Alt+↑ |
| Create a folder | Shift+Command+N | Ctrl+Shift+N |
| Get Info, Properties or selection summary | Command+I | Alt+Enter |
| Copy paths | Option+Command+C | Ctrl+Shift+C |
| Grid, List, Columns | Command+1, 2, 3 | Ctrl+Shift+2, 6, 3 |
| Move to Trash or Recycle Bin | Command+Delete | Delete |
| Filter the current list | / | / |
| Search this folder and its subfolders | Command+F | Ctrl+F |
| Show or hide the built-in terminal | Ctrl+backtick | Ctrl+backtick |
| Toggle the AI assistant | Command+J | Ctrl+J |
| Preview an item | Space | Space |
| Resize grid icons or zoom an image or PDF | Command with `+`, `-` or `0` | Ctrl with `+`, `-` or `0` |
| Open the selected item | Command+O or Command+↓ | Enter |
| Rename one or more items | Return or F2 | F2 |
| Search actions and shortcuts (搜索操作) | Command+K | Ctrl+K |
| Undo the last move or rename | Command+Z | Ctrl+Z |

Middle-click a folder to open a background tab. Middle-click a tab to close it. Switching tabs with the keyboard scrolls the active tab into view.

In the file area, Home and End go to the start or end. Page Up and Page Down move one screen at a time. macOS keeps the selection in place and Windows moves it. Hold Shift to extend a selection.

On Windows, the address field accepts quoted paths from Explorer, drive letters such as `D:` and common folder variables such as `%USERPROFILE%` and `%TEMP%`. Use the Menu key or Shift+F10 for the context menu. Alt+double-click opens Properties.

Panes showing the same folder share a listing and keep separate selections, sort orders, filters and scroll positions. If both folders have the same name, look for the differing parent in each path. A line in the theme color marks the active pane. Drag the dividers to resize the sidebar and panes. **F6** returns to one pane and retains both sets of tabs. Work Layouts (工作布局) saves the tabs and split.

Click the folder icon with a plus sign to create a folder, or the file icon beside it to create a file. Type the name at the top of the list. Enter creates the item and Esc cancels. The default `.txt` extension is editable. Right-click multiple items in the same folder to move them into a new folder together. Undo restores them.

Type the beginning of a name in the file area to jump to a match. Right-click a folder to open it in another tab, window or pane. During a drag, hover over a folder for about 0.7 seconds to enter it or hold near the upper or lower edge to scroll. Esc cancels the drag and restores the previous location. Going up selects the folder you just left.

Get Info on macOS and Properties on Windows use the system dialog for a single item. macOS may request permission to control Finder. Multiple items share a summary of counts, locations and recursive size. Use Open With to choose an application for a file.

On macOS, Command+D creates a duplicate. After Command+C, use Option+Command+V to move into the destination folder. Cut items appear dimmed on both systems. On Windows, Ctrl+1 through Ctrl+9 switch tabs and Ctrl+D has no file action.

In List, Grid or the current folder in Columns, drag from empty space to select items. Hold the pointer near the top or bottom to scroll. Hold **Command** on macOS or **Ctrl** on Windows when you start to toggle the items in the rectangle. **Esc** cancels the gesture. Click empty space to clear the selection in that pane. Drag from an icon or name to move files.

To rename one item in place, select it, pause, then click its name. For files, the extension is outside the initial selection. Press Return or Enter to save, or Esc to cancel. Double-click to open.

Large folders load in batches. **Command+A / Ctrl+A** during a read selects all matching items once the read succeeds. Press Esc to cancel a pending selection. Press **/** to filter the current list. Enter keeps the filter. Esc restores the previous filter, selection and scroll position. You can clear a filter and a folder search separately.

Right-click for actions on the current selection. Press **Command+K / Ctrl+K** to search actions by name or shortcut. For example, enter 去重 to find the duplicate checker. Search for Finder or Explorer to reveal a selected item or open the current folder in the system file manager. Disabled actions include a reason.

Dragging between columns, panes or Filepace windows moves items by default. Hold **Option** on macOS or **Ctrl** on Windows when you drop to copy. Dropping into a folder from another app copies by default. Drop a folder on a bookmark group to add a favorite, or drop items on a tag to apply it. The buttons at the bottom of each pane show the transfer direction. When both panes show the same folder, Create Duplicate (创建副本) adds a numbered copy. Cross-window dragging and exchanges with Finder or Explorer still need hands-on checks on each platform.

A cut made in Filepace authorizes a single move submission. A different file at the same source path fails validation. To move another item, select and cut it again.

### File tasks and recovery

Open File Tasks (文件任务) to follow progress, pause, resume or cancel supported tasks. A cross-volume move writes the destination and compares each regular file byte by byte before removing its source. If you cancel during verification or the contents differ, both files remain. Task cards show completed, skipped and replaced items, plus errors. Cancelling leaves files already moved at their destinations.

#### Find a file after a transfer

- Choose 未完成 to find skipped, failed, partially completed, cancelled and unstarted items. Choose 全部 to review the original selection. The destination path includes the numbered name assigned by Keep Both.
- For lists with more than five items, press **⌘F / Ctrl+F** to focus 文件名. Enter part of a source or destination name to search all pages of the current list. The review and Select All include only eligible matches. Press Esc to return to the filtered results and again to clear the filter and restore the previous page.
- If an item fails the initial checks, the whole batch stays in place. Choose 未完成 to open the page containing that item, check the location and select the files again. For an unavailable destination or overlapping selections, the task card explains why the entire batch stopped.
- If a folder merged only partly, open 合并明细 to check the children processed so far. A completion count marked 含子项 includes individual children. Use 定位来源 or 定位目标 to locate an item in Filepace. After cancellation, check the source folder for any children the task had yet to visit.
- If the active tab has multiple selections, a filter or a search, locating a file opens a new tab in the same pane. Switch back to continue with the original selection. The recorded paths reflect the time of the operation. Files may have moved or changed names since then.
- The original list shows later outcomes marked 后续. Choose 定位后续目标 to locate the actual destination of a retried or continued transfer. After undo, choose 定位来源 to find the file at its original location.

#### Continue a cancelled task or retry a failed file

- After cancelling a copy or move, choose 核对剩余 to review the sources and destination folder. Confirm to start a new task with the interrupted regular file and any unstarted regular files, including files from a cancelled queue entry. Completed, skipped, failed and partially committed items stay out of this list. Filepace asks about conflicts again. Undo a later move separately from the original move.
- If you cancelled during the initial checks, check both locations and select the files again. Do the same for folders, links, cut and paste, or a folder comparison. Clearing task history removes pending reviews.
- If a regular file failed before commit and offers 仅重试此项…, check the destination and confirm. The new task checks both ends and asks again on a name conflict. Retries and undo appear as separate tasks. The original card keeps its earlier results.
- When several files qualify, choose 核对重试 to check the destination folder and each source. Files that failed before a later cancellation have a separate retry review. The list excludes completed, skipped and partially completed items. Changed sources stay in place.
- In 核对重试 or 核对剩余, click rows to check or uncheck files. Use the left and right arrow keys to change pages. Press **⌘A / Ctrl+A** to select all or add Shift to clear all selections. Confirmation submits only the checked files across pages. The others stay available in the original task. If another window submits a listed file, return to File Tasks and review the remaining files.

#### Name conflicts and undoing moves

On a name conflict, compare both locations, sizes and modification times before choosing Skip, Keep Both or Replace. The optional rule applies only to later regular-file conflicts in this task. **Replace requires a second confirmation. The old target goes to the system Trash or Recycle Bin. Undoing a move only moves the incoming item back.** To recover the old target, open Trash (废纸篓) or Recycle Bin (回收站), search by filename or original path and select the items to restore. Choose the original location or the current folder.

- For a preview, choose 核对撤销 on the most recent move eligible for undo. Review return paths and folders to recreate or remove if empty. Confirming applies to all pages. Esc takes you back. **⌘Z / Ctrl+Z** still undoes the latest move directly.
- If another item occupies the original path, choose 定位同名项目 on the latest undo task. Resolve the collision and review the move again. If a different folder has taken the place of the original parent, restore the original folder first.

If access to the Trash is restricted on macOS, click Open System Settings (打开系统设置) to review Full Disk Access for Filepace. If you grant access, click Reload (重新读取) or restart Filepace when prompted by macOS.

#### Check files after an interruption

- After an unexpected interruption, reopen Filepace. Choose 核对 on a card marked 中断后待核对. Use the left and right arrow keys to change pages. Check the current file types and sizes for the listed sources and destinations. Choose 定位 to locate a present item or 重新检查 after reconnecting a drive. Matching names and sizes do not establish identical contents.
- For a record covering several pages, choose 检查全部位置. Filter to items found only at the source (只在来源), only at the target (只在目标), at both locations (两处都有), at neither (两处都找不到), or requiring inspection (需核实). The last group includes links, cloud placeholders and inaccessible paths. Choose 重新检查全部 after a change. Esc stops a scan or clears the current group.
- Different sizes are marked immediately. For a verified pair of same-size local regular files, choose 对比内容 to compare their bytes. Esc stops the comparison. Check the locations again if a file has changed. A match describes the contents at comparison time and cannot establish that a move completed.
- For a staging location or old target backup, choose 定位 to locate a file or 新标签页查看 to open a folder in a new tab. After checking the paths, return to the unfiltered record and choose 已核对，移除记录. Confirmation removes this record across all its pages. Filepace never automatically resumes the transfer, restores or deletes the listed files. You can temporarily hide an unverified record. Filepace checks it again on the next launch.

#### Clear task history

- Active tasks stay at the top. Each page shows up to eight finished tasks. Choose 待核对 to find interruptions, cancellations, errors, skipped items and replacements. Choose 已结束 to see the full list again.
- Choose 清理记录… in the full list. When both kinds of records are present, you can clear just the successful tasks. This keeps flagged tasks and their linked follow-ups. Clearing all reviewed records covers every page and removes the pending retry and continuation options for those tasks. Files, undo actions and startup recovery records stay intact.
- The current session holds up to 100 ordinary tasks. When full, Filepace discards independent successful tasks first. Review outstanding files before they drop out of history.

## Customize the sidebar and tags

Press **Command+, / Ctrl+,** to open Settings (设置). General (通用) controls appearance, spacing and thumbnails. Sidebar (侧栏) manages groups, favorites and shortcuts. Terminal (终端) controls the default shell, colors and font. AI Assistant (AI 助手) manages installed tools and model settings. Updates & About (更新与关于) shows the update controls and license. The sliders at the top of the sidebar open the Sidebar page directly.

Select a theme preview in General to apply it to all windows. Classic Blue (经典蓝) keeps the system folder icons. Pine (青松), Clay (陶土), Wisteria (紫藤) and Graphite (石墨) use distinct folder colors and selection styles. Dark appearance (深色外观) works with every theme. Filepace remembers both choices across launches.

Click a heading to collapse or expand it. Filepace remembers the state across launches. Right-click a location, tag or shortcut to hide it. Re-enable it under Settings → Sidebar. Tools is hidden by default. Enable it here or search for actions with **Command+K / Ctrl+K**.

### Personal Favorites and Locations

Installed builds sync Personal Favorites (个人收藏) with Finder on macOS and Quick Access (快速访问) with Explorer pins on Windows. Click the star beside the path or drop a folder on the corresponding heading to update the system list. Filepace asks before the first change to system favorites.

Right-click a favorite to open it in a new tab or the other pane, copy its path, move it to a group or remove the shortcut. Removing a local favorite leaves the folder intact. Removing a Finder favorite or unpinning a Quick Access folder also changes the system list. Choose Hide Only in Filepace (仅在 Filepace 中隐藏) to keep the system pin.

Drag a favorite within a group or right-click and choose Move Up or Move Down. This order applies only to Filepace. To follow system order again, right-click the Personal Favorites or Quick Access heading and choose 跟随访达排序 or 跟随快速访问排序.

The first sync keeps unmatched Filepace bookmarks in Local Favorites (本地收藏). Drop a bookmark on the Personal Favorites or Quick Access heading to pin it in the system. Select that group under Settings → Sidebar to refresh or disable sync. Turning sync off preserves the current bookmarks locally. Temporary profiles and unpackaged macOS binaries do not connect to system favorites.

### Folder tree

On Windows, collapse Quick Access as a group. Click a shortcut to open the folder or drop files on it. To expand subfolders, use a drive under This PC or place a bookmark in a custom group. On macOS, Personal Favorites still supports the folder tree.

Folders with arrows start collapsed. Click the arrow to view subfolders without disturbing either pane. Click the name to open it in the active pane. Use 再显示 to load the next page of up to 48 folders. Right-click a nested folder to create a folder, copy its path, open it in another tab or pane, or add a bookmark.

- Pause over a folder during a drag to reveal its children. Dropping within Filepace moves the items. Hold **Option** on macOS or **Ctrl** on Windows to copy. Drops from other apps copy by default.
- Right-click the group heading and choose 展开本组文件夹 to open the first level or 收起全部子目录 to collapse its trees. Manual disclosures persist across launches.
- Under Settings → Sidebar, select Personal Favorites or Quick Access. Turn off 显示目录树 to hide the arrows. Enable 跟随当前目录 to reveal the active folder under the closest visible, expandable parent. Automatic expansion leaves the saved branches unchanged.

### System groups

Reorder, collapse or hide a built-in group using its heading. You can also hide individual shortcuts. These preferences affect Filepace only. Only custom groups can be renamed or deleted. Choose 恢复默认侧栏 in Settings → Sidebar to reset the display and keep your favorites and custom groups.

On macOS, Personal Favorites and custom groups appear above iCloud, Locations (位置) and Tags by default.

Recents (最近使用) opens in Finder. Applications, Downloads and your home folder open in the active pane. Pinned folders appear only once.

On macOS, Locations follows Finder’s visible mounted volumes and their order. Click the computer name to browse mount points in the current pane. Network opens Finder’s network browser. Same-name volumes show their mount paths. Hover for the full path. Click the eject icon beside an eligible volume to request a safe eject. Paths already shown as bookmarks appear only once.

On macOS, open iCloud Drive (iCloud 云盘) under iCloud. Documents and Desktop appear there when synced and under Personal Favorites otherwise. Shared (共享) opens in Finder. Other cloud providers remain under Locations.

Windows shows Quick Access, This PC and Network. Home and Gallery appear when registered and enabled in Explorer. Cloud shortcuts require available sync folders. Both platforms support tags and custom groups. Built-in groups can be hidden and restored. Only custom groups can be deleted.

- **Home (主页)** shows the active tab’s recent folders, frequent folders and recent files from Explorer. When the frequent list is empty, visible Quick Access bookmarks appear in its place. Click a recent file to reveal and select it in its parent folder. Windows privacy settings may leave recent files empty.
- **Quick Access (快速访问)** follows the actual pinned list. When sync is off or unavailable, Filepace uses Windows paths for accessible local Desktop, Downloads, Documents, Pictures, Music and Videos folders.
- **This PC (此电脑)** expands with the arrow. Click the name to see drives, usage, total capacity and available space. Open a drive or choose Directory Analysis or Smart Diagnosis. Use the back arrow, **Alt+Left** or **Esc** to return to your previous file list.
- **Cloud (云盘)** checks registered sync roots and local account paths for OneDrive, iCloud Drive and Dropbox. Google Drive, Baidu Netdisk and Aliyun Drive need to expose an identifiable sync root or mounted volume. Filepace shows accessible folders and favors existing bookmarks over duplicate shortcuts.
- **Gallery, Network and Linux** open in Explorer. Gallery appears when registered on the system. Linux requires a registered WSL distribution.

A cloud marks an online-only item. A down arrow on the cloud means macOS reports an active download. Hover for details. Filepace skips automatic thumbnails and text excerpts for these items. Download the file in Finder or Explorer, then refresh the list to preview it locally.

The thin bar under a drive shows how much of its capacity is in use. Hover over the drive for the used space, percentage, available space and total capacity. Drives with unknown capacity appear without a bar. Right-click a drive to open Directory Analysis (目录分析) or Smart Diagnosis (智能诊断) for that drive. Both panes keep their locations and selections.

### Custom groups

Click New Group (新建分组) to add as many groups as you need. Drop a folder on the heading or click the plus button to bookmark the current folder. Drag a bookmark to a group or right-click it and use Move to Group (移动到分组) to choose an existing group or create one. Filing a system favorite into a custom group leaves the system pin intact and displays it once in Filepace.

Right-click a custom group heading to rename, reorder, hide or delete it. Filepace asks for confirmation before deleting a group. With sync enabled, deleting a group returns synced entries to Personal Favorites and removes its local-only shortcuts. With sync off, all its entries return to Personal Favorites. Deleting a group leaves files and folders on disk unchanged.

### File tags

Tags (标签) are visible by default. Drop an item on a tag to apply it. To add or remove tags in bulk, select items and choose File Tags (文件标签) under **Command+K / Ctrl+K**. New Tag (新增标签) lets you name a tag and pick one of seven colors or leave it uncolored. You can hide the dots beside filenames separately under Settings → Sidebar → Tags.

Click a standard color to find tags of that color or a custom tag to search by name in the active pane. Filepace checks system index results, local records and direct children of the current folder. It can miss unindexed files elsewhere. Filepace uses Finder tags on macOS and file keywords with locally stored colors on Windows. If the system cannot write tags, Filepace stores them in the local profile.

## Icons and file previews

Windows uses the hidden attribute. Ordinary dotfiles such as `.env` and `.gitignore` remain visible. macOS hides dotfiles and items with the system hidden flag by default. Lists, columns and searches follow the same rules.

Choose List, Columns or Grid independently per tab. Photos show thumbnails and PDFs show the first page. Word, Excel and PowerPoint documents use the system file icons when available. In Grid, use the plus and minus buttons at the bottom right to choose from three sizes. Click the size label to reset. To hide thumbnails, open Settings or search for 隐藏文件缩略图 under **Command+K / Ctrl+K**.

On macOS, applications display their own icons. Double-click to launch an app. Press Space to inspect its icon, version and location. Right-click and choose Show Package Contents (显示包内容) to browse the bundle.

Select a file and press **Space** to preview it. Press Space again or Esc to return. Up and Down move between files, staying within the selection when you select multiple files.

- **Images and PDFs** support zoom and fit to width. Use Left and Right to turn PDF pages or Home and End to jump to the first or last page.
- **Markdown, CSV, TSV and JSON** can switch between formatted content and source. Markdown uses placeholders for images and leaves links inactive. Use Page Up and Page Down to scroll long documents. Text previews support UTF-8, UTF-16 with a byte order mark and common GB18030 files. They show up to about 64 KB and support copying the full text of files up to 4 MiB.
- **DOCX, XLSX and PPTX** previews show paragraphs, worksheets or slide text in presentation order. Large documents may be truncated. Formulas show saved values only. Use Quick Look on macOS to check the original layout or reveal the file in Explorer on Windows.
- **ZIP** previews show a read-only listing of up to 250,000 entries.

## Organize and inspect files

- Use **Command+K / Ctrl+K** to create a ZIP or extract one or more ZIPs. Choose the destination and review each output folder before extracting.
- Select up to 10,000 items in one folder and press **F2**. Use a numbered template, find and replace text, or add a prefix and suffix. The pattern `{n}-{name}` adds a three-digit number before the name and preserves the extension. Jump to a conflict and review the list before applying or undoing a batch rename.
- Compare Folders (对比目录) checks names, types, sizes and modification times at the current level. Choose 核对内容 for a byte comparison of same-name regular files. Matching folders are marked as uninspected. Select differences and a copy direction, then review and confirm the copy. Copying a folder includes its contents. Items unique to the destination stay in place.
- Directory Analysis (目录分析) shows folders, large files and categories by logical size and supports saved baselines. Check Duplicate Files (检查重复文件) groups candidates by size and SHA-256. Search groups, preview files, reveal their locations or verify bytes. Estimated savings use logical size and may overstate the space you could recover. Analysis leaves files unchanged.
- In the treemap, select a folder to drill down or a file to select it in Filepace. The duplicate checker uses the same behavior. Filepace opens a new tab if the file is in another folder or the current tab has a search or filter. Smart Diagnosis (智能诊断) uses local metadata to prioritize items for review. You decide which files to keep.
- Combine name, category, modification date range and minimum size. Name searches try Spotlight or Windows Search and fall back to scanning when the index yields no usable matches. Choose Full Scan (完整扫描) to walk the same volume directly if an index misses files. Results are limited to 10,000 items. Rename, update or remove saved searches and layouts in Work Layouts.

## Terminals

Right-click a single folder and choose 在外部终端打开 to open it in an external terminal or 在内置终端打开 for a new built-in tab. Right-click empty space in the file list to use the pane’s current folder. The arrow next to the terminal button lets you choose an installed app for one launch without changing your default.

Press <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> to show or hide the bottom panel. The shell starts on first use. Click **+** to start another tab in the active pane’s folder. Each session keeps its own working directory. Drag the top edge to resize the panel or use the maximize button to fill the window. Commands keep running while the panel is hidden. Filepace asks before closing a live tab, closing its window or quitting with active sessions.

In Settings → Terminal (设置 → 终端), choose what the toolbar button opens, the shell for new tabs and the default external app. The 终端设置 shortcut in the toolbar menu opens this tab directly.

The built-in terminal follows the Filepace theme by default. Click a swatch to preview and apply a separate color scheme. Changes to colors, font and size apply without restarting your shell. On macOS, plain `ls` distinguishes folders by color. Filepace colors the default system zsh prompt and preserves custom prompts. Your shell controls command syntax highlighting.

- **macOS** supports Terminal, iTerm2, Ghostty, WezTerm, Alacritty and Warp. Built-in tabs use your default shell or your choice of zsh or bash.
- **Windows** supports Windows Terminal, PowerShell, Command Prompt, Git Bash, WezTerm and Alacritty. Built-in tabs prefer PowerShell 7 and fall back to Windows PowerShell. You can also choose CMD. Use PowerShell for network shares.
- **Custom apps** can be local `.app` bundles or `.exe` files. Review the app and folder before confirming. The app determines whether it honors the starting folder.

Drag to select text in the built-in terminal. If the running program captures the mouse, hold **Shift** while dragging.

- On **Windows**, press **Ctrl+C** to copy the selected text and clear the selection. With no text selected, **Ctrl+C** interrupts the command. Press **Ctrl+V** to paste. **Ctrl+Shift+C** and **Ctrl+Shift+V** also copy and paste.
- On **macOS**, press **Command+C** to copy, **Command+V** to paste and **Ctrl+C** to interrupt the command.

Filepace cannot undo file changes made by shell commands. Filepace does not save terminal sessions. Your shell controls its own command history.

## AI assistant

Press **Command+J / Ctrl+J** to open the file assistant and run a local query. To ask an external assistant, install its CLI and sign in there first. In Settings → AI assistant (设置 → AI 助手), set a default assistant, hide tools, specify an executable or choose from the models and reasoning options the tool supports.

Drag the left edge of the assistant to resize it. Filepace remembers the width and fits the panel to smaller windows.

The folder at the top follows the active tab and pane. Hover over its name for the full path. Pin the folder for this conversation, or unpin to resume following the active pane. Choose 返回目录 to return to a pinned folder. In split view, switch panes or compare the two folders. Click the assistant name for provider, model and reasoning settings.

### Run local queries

No assistant account is needed. Try these prompts without attachments. When the button reads 本机查询, Enter runs a local query. To send the question to an external assistant instead, choose 改用助手… and review the outgoing information.

- **你在哪个目录？** or **pwd** shows the full path used by local tools. External assistants start in a separate temporary directory.
- **How much free space is left?** shows capacity and free space for the volume. Choose 分析此目录并给出清理建议 for local cleanup suggestions or 分析整盘… to review a volume scan before starting it.
- **Folder cleanup suggestions** scans the folder at the top of the assistant panel. Review up to two categories ranked by size. Click the folder icon beside an example to locate the file or 完整诊断 for all categories. Sizes are logical file lengths. Actual space savings may differ. The scan leaves files untouched.
- **Folder size** scans the current folder recursively. To scan a selected subfolder, choose 统计所选文件夹.
- **Largest files** shows up to three files with buttons to reveal them. Select the top two together when both are directly inside the current folder.
- **Files modified today** opens a search tab using local calendar dates. Choose 选中结果 to select the visible results.

Filepace excludes local queries and results from outgoing history. Use 核对摘要并提问 to review a summary before sending it. The grid icon in the folder bar brings back suggested actions during a conversation.

### Review disk space

The disk icon above the input adds the volume figures for review. Choose 整个目录摘要 to scan the folder. Neither summary requires a file list.

Right-click the drive and choose 智能诊断. For the current folder, use 目录分析 or 矩形树图 in the assistant pane. Filepace scans locally. Choose 交给文件助手 to draft a question with the report. Review the counts, logical sizes, skipped items and free space under 发送范围. Select 附上最多 5 个子目录名 to include up to five subfolder names. Confirm before sending.

查找重复文件 reads candidate files locally. The AI 分析 action on the results page prepares a summary without attaching file contents.

### Choose what to send

Click the eye icon below the input to review 发送范围. Selecting files alone keeps their names local.

- **Counts, types and sizes.** Choose 列表概况 for the visible list or 选区概况 for the selection. For example, select files and ask “How much space do these files take up?” Press Enter to review the summary, then 确认发送 to send it. The overview includes all displayed or selected rows, even beyond the first 20. Search and filters limit the rows included. It omits names, paths, search terms and file contents and does not scan inside folders.
- **Grouping and renaming.** Use 附上列表 or 附上所选 to replace the overview with names, types and sizes for up to the first 20 items. Use 附上所选 for a rename preview.
- **Individual references.** Type `@` and part of a filename to search the active pane’s list. Use ↑ or ↓ to choose a match and Enter to add it to the draft. Esc closes the suggestions and keeps your text. Click × to remove a reference.
- **No new attachment.** Choose 移除附件. Select 不附带 under 历史 to exclude earlier attachments and messages too. Refresh or remove an outdated attachment if the location, list or selection changes.

For additional details under 发送范围, remove the overview or switch to an item list first.

- 修改时间 adds modification times. 磁盘空间 adds total and available space on the volume. For individual references, Filepace uses the first item's parent folder.
- 仅统计一层 counts direct files and subfolders in each listed folder and sums just the direct files. 递归统计 includes all levels. Both add totals without child names.
- 整个目录摘要 covers the entire current directory, including hidden, unselected and filtered items, even if the list contains only 20 rows. Skipped items are counted separately. On macOS, scans skip other volumes. A startup disk scan also skips `/Volumes` and `/System/Volumes` to avoid counting the Data volume twice.
- Use 读取拖入项属性 to add properties to dropped references. Choose 返回编辑 to edit again. For enriched lists and reports, choose 核对, then 确认发送. Refresh the attachment if the location, selection or list changes.

### Connect an assistant

Filepace looks for Codex, Claude Code, Antigravity, OpenCode, Gemini CLI, Qwen Code, Kimi CLI, DeepSeek Harness, CodeBuddy Code, Qoder, Qoder CN, Cursor Agent, GitHub Copilot CLI and ZCode. Codex and Claude Code prefer their native connections and can use installed ACP adapters. The others require an ACP-compatible version.

- Rescan (重新检测) only looks for programs. Check connection (检查连接) starts the selected tool without sending a prompt. Pick a model if the tool supplies a list, or enter its ID. After confirmation, Test reply (测试回复) sends a fixed message without attachments or history and may use account quota.
- **Antigravity** uses Google's [CLI and ACP interface](https://antigravity.google/docs/cli/acp/). In Settings → AI Assistant → Antigravity, select 安装 Antigravity CLI if you only have the desktop app. After confirmation Filepace verifies the download's SHA-512 digest and publisher signature and installs it under Filepace user data. Existing programs and the system PATH are unchanged. Choose 检查连接 to use the CLI's sign-in. If needed, select 使用 Google 登录 to authorize in your browser. You may need to sign in separately from the desktop app. The CLI supplies the available models.
- **DeepSeek Harness** connects through `dsh --profile acp`. Choose 检查连接, then 选择 next to the model. Choose the provider and model and use the reasoning levels advertised for the session. Apply the change and check again to refresh them. If a saved model is unavailable, choose another or clear the model and restore default effort. Enter only the full path to `dsh` or `dsh.cmd` on Windows. Filepace checks global pnpm directories. If it finds only a cached npx installation, review the suggested path before using it.
- **ZCode** requires a signed-in ZCode installation and a separately installed third-party [zcode-acp-server](https://github.com/william0wang/zcode-acp) adapter. Select the adapter executable. Filepace requests `plan` mode and stops if the session does not confirm it.
- **Custom ACP** (自定义 ACP) stores one name, executable path and argument list. Use a trusted ACP program that supports standard input and output. Separate arguments with spaces, as in `--profile acp`. Use a JSON array for arguments containing spaces, as in `["--name","my agent"]`. Names and arguments are saved locally in plain text. Keep credentials out of these fields.

### Search and organize

Press Enter to send or review the draft and Shift+Enter for a new line. You can stop generation, copy replies or regenerate the last answer.

- Use 自定义搜索条件 to describe files, such as “videos larger than 100 MiB modified last month”. Choose 查看搜索条件 to review or edit the filters before searching.
- Select 2–10,000 items in one folder and choose 批量改名与预览 to edit the rename rule locally, or 让助手设计改名规则 to draft a question. The assistant receives names and attributes for up to the first 20 items. Filepace previews numbering, find-and-replace or prefix and suffix rules locally for the entire selection. Keep the selection and order unchanged, then review and confirm the rename.
- 整理文件分组 includes modification dates when available and groups only the items shared. With a selection attached, select a group or choose 移到… to pick a destination and confirm the move. Directory analysis, duplicate results, folder comparisons and ZIP previews can also prepare a summary and question for review before sending.

打包为 ZIP… checks the selection again at confirmation.

### Continue across folders

Switching folders, tabs or panes keeps the conversation open. For example, ask “What types of files are in this folder?” in the right pane and send its list overview. Switch to the left pane and ask “What about here?” Review the new overview and the history from the right pane. An intervening request like “Use four columns” can carry over to the new list. If you had shared only a selection, select items in the new location first. Folder labels and path tooltips next to earlier questions stay local. Filepace identifies the locations of past questions relative to this one using labels such as 本轮目录 and 其他目录 1. The numbering applies only to the current request.

Under 发送范围, 最近 3 轮 includes the three most recent completed external exchanges, including questions, shared attachments and the first 3,000 characters of each answer. Local queries, errors and stopped replies do not count. Choose 仅当前位置 to keep only exchanges from the same folder and pane within those three, or 不附带 to turn off history. Each conversation keeps its own setting.

New chats start without file information. Filepace keeps drafts and conversations separate by connection in each window, with up to 30 turns per chat. Closing the window discards them. File references and lists omit file contents and full paths.

Filepace starts assistants in a temporary directory and declines protocol requests for file operations or terminal access. External tools may send data to their services, retain logs and use account quota. ACP assistants retain their own OS permissions. Choose tools you trust.

## Updates

Under Settings → Updates and About (更新与关于), click the [GitHub project address](https://github.com/zhaoguhong/filepace) to open the repository or use the adjacent button to copy the URL.

Starting with 0.24.0, Filepace checks at launch and every six hours by default. It downloads matching signed stable installers in the background, verifies their signatures and retries failed checks quietly. Existing opt-outs are preserved.

If you are upgrading from 0.27.1 or earlier, follow the instructions in that version. You may still have to drag Filepace into Applications on Mac or confirm in Windows setup once. The following steps apply when you see 安装并重启.

- **Update details (更新内容)** shows the release notes when supplied. Open the update panel from the sidebar to see download progress and retries.
- **Install and restart (安装并重启)** saves all windows and restores tabs, split panes and focus after updating. Finish or cancel file tasks first. If terminals are running, Filepace asks before ending them. Running commands do not resume.
- **Remind me later (稍后提醒)** delays the banner by one hour. After a restart, Filepace can reuse a cached installer after checking the version and verifying the signature again.
- **Recovery.** A preparation failure leaves Filepace open. If the new app exits before restoring the workspace, the updater tries to restore and reopen the previous version. On macOS, use a DMG for manual installation if the current location is read-only. On Windows, start the registered installation from the Start menu. System security prompts may still appear.
- Turn off **后台自动下载并验证签名** to keep automatic checks and choose when to download. Turning off **启动时及每 6 小时检查更新** stops automatic checks and downloads. You can still check manually or open the release page if a check fails. Install previews manually.

On Windows, stable setup asks Filepace to quit. If the app is still in use, finish file tasks and respond to any terminal prompt before choosing **Retry**. On older versions with multiple windows, press **Ctrl+Q** in Filepace to save the entire workspace and quit. See the [platform verification notes](scope.md).
