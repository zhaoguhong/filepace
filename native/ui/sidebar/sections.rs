use super::*;
use crate::favorites::{Location, VolumeSpace};

pub(super) struct Section {
    pub id: String,
    pub title: String,
    pub icon: &'static str,
    pub bookmarks: bool,
    pub links: Vec<Link>,
}

#[derive(Clone)]
pub(super) struct Link {
    pub key: String,
    bookmark: bool,
    pub(super) quick_access: bool,
    pub position: usize,
    pub root: Option<PathBuf>,
    pub depth: usize,
    pub title: String,
    pub icon: &'static str,
    pub path_hint: Option<String>,
    pub space: Option<VolumeSpace>,
    pub action: Action,
    #[cfg(target_os = "macos")]
    pub eject: Option<crate::favorites::eject::Target>,
}

impl Section {
    // Explorer presents these as direct entries. Keep section IDs for
    // visibility, ordering and existing custom layouts.
    pub fn inline(&self) -> bool {
        !self.bookmarks && matches!(self.id.as_str(), "explorer" | "cloud" | "network")
    }

    pub fn expanded(&self, profile: &Profile) -> bool {
        self.inline() || !profile.sidebar.collapsed(&self.id)
    }

    pub fn shown(&self, profile: &Profile) -> bool {
        profile.sidebar.visible(&self.id)
            && (!(self.inline() || self.id == "locations")
                || self.links.iter().any(|link| link.visible(profile)))
    }

    fn new(id: &str, title: &str, icon: &'static str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon,
            bookmarks: false,
            links: Vec::new(),
        }
    }
    fn push(&mut self, key: &str, title: &str, icon: &'static str, action: Action) {
        self.links.push(Link {
            key: format!("{}:{key}", self.id),
            bookmark: false,
            quick_access: false,
            position: self.links.len(),
            root: None,
            depth: 0,
            title: title.into(),
            icon,
            path_hint: None,
            space: None,
            action,
            #[cfg(target_os = "macos")]
            eject: None,
        });
    }
}

impl Link {
    pub(super) fn subfolder(
        root: &Path,
        root_id: usize,
        depth: usize,
        entry: &crate::browser::Entry,
    ) -> Self {
        Self {
            key: format!("tree:{root_id}:{}", entry.path.display()),
            bookmark: false,
            quick_access: false,
            position: 0,
            root: Some(root.to_owned()),
            depth,
            title: entry.name.clone(),
            icon: folder_icon(&entry.path),
            path_hint: None,
            space: None,
            action: Action::Go(entry.path.clone()),
            #[cfg(target_os = "macos")]
            eject: None,
        }
    }

    pub fn computer(&self) -> bool {
        #[cfg(any(windows, test, feature = "ui-smoke"))]
        {
            matches!(self.action, Action::Explorer(explorer::Kind::Computer))
        }
        #[cfg(not(any(windows, test, feature = "ui-smoke")))]
        {
            false
        }
    }

    pub fn height(&self) -> f32 {
        if self.depth > 0 {
            return 27.;
        }
        let base = if self.path_hint.is_some() { 46. } else { 30. };
        if self.space.is_some() {
            base + 10.
        } else {
            base
        }
    }

    pub fn section(&self) -> &str {
        self.key.split_once(':').expect("section-prefixed link").0
    }

    pub fn bookmark(&self) -> Option<&Path> {
        if let Action::Go(path) = &self.action
            && self.bookmark
        {
            return Some(path);
        }
        None
    }

    pub fn swatch(&self) -> bool {
        matches!(&self.action,Action::FilterTag(name,color) if crate::tags::default_color(name)==Some(*color))
    }

    // Keep per-folder hide settings when Windows sync roots move out
    // of the old locations section.
    pub fn visibility_key(&self) -> std::borrow::Cow<'_, str> {
        if let Some(path) = self.key.strip_prefix("cloud:") {
            return format!("locations:{path}").into();
        }
        self.key.as_str().into()
    }

    pub fn enabled(&self, profile: &Profile) -> bool {
        match self.bookmark() {
            Some(path) => profile.sidebar.favorite_visible(path),
            None => profile.sidebar.visible(&self.visibility_key()),
        }
    }

    pub fn visible(&self, profile: &Profile) -> bool {
        if (self.key.starts_with("locations:") || self.key.starts_with("cloud:"))
            && let Action::Go(path) = &self.action
            && profile.has_bookmark(path)
            && profile.sidebar.favorite_visible(path)
            && profile.sidebar.visible(profile.sidebar.group_of(path))
        {
            return false;
        }
        self.enabled(profile)
    }

    pub fn symbol(&self, p: Palette, active: bool) -> Div {
        let node = row().w(px(16.)).flex_shrink_0().justify_center();
        if let Action::FilterTag(_, color) = self.action {
            node.child(tag_picker::tag_dot(color, p))
        } else {
            node.child(icon(
                self.icon,
                16.,
                if active { p.accent } else { p.muted },
            ))
        }
    }
}

pub(super) fn folder_icon(path: &Path) -> &'static str {
    use std::sync::OnceLock;
    static KNOWN: OnceLock<Vec<(PathBuf, &'static str)>> = OnceLock::new();
    let icons = KNOWN.get_or_init(|| {
        [
            (dirs::home_dir(), "house"),
            (dirs::desktop_dir(), "monitor"),
            (dirs::download_dir(), "download"),
            (dirs::document_dir(), "file-text"),
            (dirs::picture_dir(), "image"),
            (dirs::audio_dir(), "music"),
            (dirs::video_dir(), "film"),
            #[cfg(target_os = "macos")]
            (Some("/Applications".into()), "grid-2x2"),
        ]
        .into_iter()
        .filter_map(|(p, i)| p.map(|p| (p, i)))
        .collect()
    });
    icons
        .iter()
        .find(|(p, _)| profile::bookmark_key(p) == profile::bookmark_key(path))
        .map_or("folder", |(_, icon)| *icon)
}

fn locations(items: &[Location]) -> Section {
    let mut places = Section::new("locations", "位置", "map-pin");
    for item in items {
        match item {
            #[cfg(any(windows, test, feature = "ui-smoke"))]
            Location::Explorer(_) => continue,
            #[cfg(target_os = "macos")]
            Location::Computer(name) => {
                places.push("computer", name, "laptop", Action::Go("/Volumes".into()))
            }
            #[cfg(target_os = "macos")]
            Location::Network => places.push(
                "network",
                "网络",
                "globe",
                Action::Finder("Applications/Network.app"),
            ),
            #[cfg(target_os = "macos")]
            Location::ICloud { .. } => continue,
            Location::Cloud(folder) => places.push(
                &folder.path.to_string_lossy(),
                &folder.name,
                "cloud",
                Action::Go(folder.path.clone()),
            ),
            Location::Volume {
                folder,
                space,
                #[cfg(target_os = "macos")]
                target,
            } => {
                places.push(
                    &folder.path.to_string_lossy(),
                    &folder.name,
                    "hard-drive",
                    Action::Go(folder.path.clone()),
                );
                let link = places.links.last_mut().unwrap();
                link.space = *space;
                #[cfg(target_os = "macos")]
                {
                    link.eject = target.clone();
                }
            }
        }
    }
    let mut counts = std::collections::HashMap::new();
    for link in &places.links {
        if link.icon == "hard-drive" {
            *counts.entry(link.title.clone()).or_insert(0) += 1;
        }
    }
    for link in &mut places.links {
        if link.icon == "hard-drive"
            && counts.get(&link.title).is_some_and(|n| *n > 1)
            && let Action::Go(path) = &link.action
        {
            link.path_hint = Some(path.display().to_string());
        }
    }
    places
}

#[cfg(target_os = "macos")]
fn finder_sections(personal: &mut Section, profile: &Profile, items: &[Location]) -> Section {
    let mut cloud = Section::new("icloud", "iCloud", "cloud");
    let drive = items.iter().find_map(|item| match item {
        Location::ICloud {
            root,
            documents,
            desktop,
        } => Some((root, documents, desktop)),
        _ => None,
    });
    // Native shortcuts are display-only. Never insert them into the list
    // synchronized with Finder or re-create an explicitly hidden bookmark.
    let shortcut = |section: &mut Section, key: &str, title: &str, icon, path: PathBuf| {
        if !profile.has_bookmark(&path) {
            section.push(key, title, icon, Action::Go(path));
        }
    };
    shortcut(
        personal,
        "applications",
        "应用程序",
        "grid-2x2",
        "/Applications".into(),
    );
    if let Some(path) = dirs::download_dir() {
        shortcut(personal, "downloads", "下载", "download", path);
    }
    if let Some(path) = dirs::home_dir() {
        shortcut(personal, "home", &crate::tools::name(&path), "house", path);
    }
    if let Some((root, _, _)) = drive {
        shortcut(&mut cloud, "drive", "iCloud 云盘", "cloud", root.clone());
    } else {
        cloud.push(
            "drive",
            "iCloud 云盘",
            "cloud",
            Action::Finder("Applications/iCloud Drive.app"),
        );
    }
    for (key, title, icon, synced, local) in [
        (
            "documents",
            "文稿",
            "file-text",
            drive.and_then(|(_, docs, _)| docs.as_ref()),
            dirs::document_dir(),
        ),
        (
            "desktop",
            "桌面",
            "monitor",
            drive.and_then(|(_, _, desktop)| desktop.as_ref()),
            dirs::desktop_dir(),
        ),
    ] {
        if let Some(path) = synced {
            shortcut(&mut cloud, key, title, icon, path.clone());
        } else if let Some(path) = local {
            shortcut(personal, key, title, icon, path);
        }
    }
    cloud.push(
        "shared",
        "共享",
        "users",
        Action::Finder("Resources/MyLibraries/SharedDocuments.cannedSearch"),
    );
    cloud
}

#[cfg(any(windows, test, feature = "ui-smoke"))]
fn explorer_sections(app: &Desktop, sections: &mut Vec<Section>, mut disks: Section) {
    use crate::favorites::Place;
    use explorer::Kind;
    let profile = &app.profile;
    let shell = app.system.locations.iter().find_map(|item| match item {
        Location::Explorer(config) => Some(config),
        _ => None,
    });
    let mut start = Section::new("explorer", "主页与图库", "house");
    if shell.is_some_and(|s| s.home) {
        start.push("home", "主页", "house", Action::Explorer(Kind::Home));
    }
    if shell.is_some_and(|s| s.gallery) {
        start.push("gallery", "图库", "image", Action::Place(Place::Gallery));
    }
    if let Some(config) = shell
        && (!app.system.active(profile) || app.system.error.is_some())
    {
        let mut seen = std::collections::HashSet::new();
        for folder in &config.known {
            if !profile.has_bookmark(&folder.path)
                && seen.insert(profile::bookmark_key(&folder.path))
            {
                sections[0].push(
                    &folder.path.to_string_lossy(),
                    &folder.name,
                    folder_icon(&folder.path),
                    Action::Go(folder.path.clone()),
                );
            }
        }
    }
    // Both real pins and known-folder fallbacks are direct shortcuts.
    for link in &mut sections[0].links {
        link.quick_access = true;
    }
    if !start.links.is_empty() {
        sections.insert(0, start);
    }
    let mut cloud = Section::new("cloud", "云盘", "cloud");
    for item in &app.system.locations {
        if let Location::Cloud(folder) = item {
            cloud.push(
                &folder.path.to_string_lossy(),
                &folder.name,
                "cloud",
                Action::Go(folder.path.clone()),
            );
        }
    }
    // Mapped providers can be both a drive and a sync root. Retain the full
    // drive snapshot for This PC, and display just one sidebar shortcut.
    disks.links.retain(|link| {
        if link.icon == "cloud" { return false; }
        if let Action::Go(path) = &link.action && let Some(sync) = cloud.links.iter_mut().find(|c|
            matches!(&c.action, Action::Go(p) if profile::bookmark_key(p) == profile::bookmark_key(path))
        ) {
            sync.space = link.space;
            return !profile.sidebar.visible("cloud") || !sync.visible(profile);
        }
        true
    });
    if !cloud.links.is_empty() {
        let mut names = std::collections::HashMap::new();
        for link in &cloud.links {
            *names.entry(link.title.clone()).or_insert(0) += 1;
        }
        for link in &mut cloud.links {
            if names[&link.title] > 1
                && let Action::Go(path) = &link.action
            {
                link.path_hint = Some(path.display().to_string());
            }
        }
        sections.insert(usize::from(sections[0].id == "explorer"), cloud);
    }
    disks.title = "此电脑".into();
    disks.icon = "monitor";
    disks.push(
        "computer",
        "此电脑",
        "monitor",
        Action::Explorer(Kind::Computer),
    );
    disks.links.rotate_right(1);
    sections.push(disks);
    let mut network = Section::new("network", "网络", "globe");
    network.push("network", "网络", "globe", Action::Place(Place::Network));
    if shell.is_some_and(|s| s.linux) {
        network.push("linux", "Linux", "terminal", Action::Place(Place::Linux));
    }
    sections.push(network);
}

pub(super) fn sections(app: &Desktop, tags: &crate::tags::Tags) -> Vec<Section> {
    let profile = &app.profile;
    let mut sections = Vec::new();
    let mut groups = std::collections::HashMap::new();
    for g in &profile.sidebar.groups {
        groups.insert(g.id.as_str(), sections.len());
        let mut section = Section::new(
            &g.id,
            &g.name,
            if g.id == "common" {
                "bookmark"
            } else {
                "folder"
            },
        );
        section.bookmarks = true;
        sections.push(section);
    }
    #[cfg(any(windows, test, feature = "ui-smoke"))]
    let explorer = cfg!(windows)
        || app
            .system
            .locations
            .iter()
            .any(|l| matches!(l, Location::Explorer(_)));
    #[cfg(all(target_os = "macos", not(any(test, feature = "ui-smoke"))))]
    let explorer = false;
    #[cfg(target_os = "macos")]
    if !explorer {
        sections[0].push(
            "recents",
            "最近使用",
            "clock",
            Action::Finder("Applications/Recents.app"),
        );
    }
    let locations = locations(&app.system.locations);
    let capacities: std::collections::HashMap<_, _> = locations
        .links
        .iter()
        .filter_map(|disk| match (&disk.action, disk.space) {
            (Action::Go(path), Some(space)) => Some((profile::bookmark_key(path), space)),
            _ => None,
        })
        .collect();
    for (i, fav) in profile.favorites.iter().enumerate() {
        if let Some(&index) = groups.get(profile.sidebar.group_of(&fav.path)) {
            sections[index].push(
                &i.to_string(),
                &fav.name,
                folder_icon(&fav.path),
                Action::Go(fav.path.clone()),
            );
            // A mounted root shown as a favorite suppresses the duplicate
            // location. Keep its meter on the single visible row.
            let link = sections[index].links.last_mut().unwrap();
            link.bookmark = true;
            link.space = capacities
                .get(profile::bookmark_key(&fav.path).as_ref())
                .copied();
        }
    }
    if explorer {
        #[cfg(any(windows, test, feature = "ui-smoke"))]
        {
            sections[0].title = "快速访问".into();
            sections[0].icon = "bookmark";
            explorer_sections(app, &mut sections, locations);
        }
    } else {
        #[cfg(target_os = "macos")]
        {
            let cloud = finder_sections(&mut sections[0], profile, &app.system.locations);
            sections.push(cloud);
            sections.push(locations);
        }
    }
    let mut labels = Section::new("tags", "标签", "tags");
    let mut names = tags.clone();
    if let Some(pins) = profile.pinned_tags.as_object() {
        for (name, color) in pins {
            if let Some(color) = color.as_u64().filter(|n| *n <= 7)
                && !name.trim().is_empty()
            {
                let entry = names.entry(name.to_owned()).or_default();
                if *entry == 0 {
                    *entry = color as u8;
                }
            }
        }
    }
    let mut colors = names.into_iter().collect::<Vec<_>>();
    colors.sort_by_key(|(_, color)| [7, 6, 3, 5, 4, 2, 0, 1][(*color).min(7) as usize]);
    for (name, color) in colors {
        labels.push(&name, &name, "tag", Action::FilterTag(name.clone(), color));
    }
    sections.push(labels);
    let mut tools = Section::new("tools", "工具", "wrench");
    tools.push("layouts", "工作布局", "panels-top-left", Action::Layouts);
    tools.push("compare", "对比目录", "columns-2", Action::Compare);
    tools.push("usage", "目录分析", "chart-pie", Action::Usage);
    tools.push("duplicates", "检查重复文件", "files", Action::Duplicates);
    sections.push(tools);
    let mut footer = Section::new("footer", "快捷入口", "panel-bottom");
    footer.push(
        "new-group",
        "新建分组",
        "folder-plus",
        Action::Edit(Edit::SidebarGroup(None, GroupOrigin::Sidebar)),
    );
    footer.push("trash", TRASH_NAME, "trash", Action::Bin);
    footer.push("tasks", "文件任务", "list-checks", Action::Tasks);
    footer.push("settings", "设置", "settings", Action::Settings);
    let order = &profile.sidebar.section_order;
    if !order.is_empty() {
        sections.sort_by_key(|section| {
            order
                .iter()
                .position(|id| id == &section.id)
                .unwrap_or(usize::MAX)
        });
    }
    sections.push(footer);
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_and_custom_bookmarks_precede_locations_and_use_folder_icons() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Desktop::load(dir.path().to_owned()).unwrap();
        let id = app.profile.sidebar.add_group("项目").unwrap();
        let item = Favorite {
            name: "示例".to_owned(),
            path: dir.path().join("folder"),
        };
        app.profile.favorites.push(item.clone());
        app.system.locations.push(Location::Volume {
            folder: item,
            space: VolumeSpace::new(100, 40),
            #[cfg(target_os = "macos")]
            target: None,
        });
        let list = sections(&app, &Default::default());
        let ids = list
            .iter()
            .map(|section| section.id.as_str())
            .collect::<Vec<_>>();
        #[cfg(windows)]
        assert_eq!(
            ids,
            [
                "common",
                &id,
                "locations",
                "network",
                "tags",
                "tools",
                "footer"
            ]
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            ids,
            [
                "common",
                &id,
                "icloud",
                "locations",
                "tags",
                "tools",
                "footer"
            ]
        );
        let favorite = list
            .iter()
            .find(|s| s.id == "common")
            .unwrap()
            .links
            .iter()
            .find(|l| l.bookmark().is_some())
            .unwrap();
        assert_eq!(favorite.icon, "folder");
        assert_eq!(favorite.tree_path().is_some(), cfg!(target_os = "macos"));
        assert_eq!(favorite.space, VolumeSpace::new(100, 40));
        let disk = list
            .iter()
            .find(|s| s.id == "locations")
            .unwrap()
            .links
            .iter()
            .find(|link| link.icon == "hard-drive")
            .unwrap();
        assert!(!disk.visible(&app.profile));
        app.profile.sidebar.toggle_visible("common");
        assert!(disk.visible(&app.profile));
    }

    #[test]
    fn classic_explorer_keeps_tags_and_custom_groups_without_optional_providers() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = Desktop::load(temp.path().into()).unwrap();
        app.system
            .locations
            .push(Location::Explorer(Default::default()));
        let id = app.profile.sidebar.add_group("工作").unwrap();
        let list = sections(&app, &Default::default());
        let titles: Vec<_> = list
            .iter()
            .filter(|s| s.shown(&app.profile) && s.id != "footer")
            .map(|s| s.title.as_str())
            .collect();
        assert_eq!(titles, ["快速访问", "工作", "此电脑", "网络", "标签"]);
        assert!(list[2].links[0].computer());
        app.profile.sidebar.toggle_collapsed("locations");
        assert!(!list[2].expanded(&app.profile));
        assert!(list[2].shown(&app.profile));
        app.profile.sidebar.toggle_visible("locations");
        assert!(!list[2].shown(&app.profile));
        assert!(app.profile.sidebar.remove_group("locations").is_err());
        app.profile.sidebar.remove_group(&id).unwrap();
    }

    #[test]
    fn explorer_respects_unpins_offline_fallback_and_preexisting_hidden_drives() {
        use crate::favorites::Explorer;
        let temp = tempfile::tempdir().unwrap();
        let mut app = Desktop::load(temp.path().into()).unwrap();
        let known = Favorite {
            name: "文档".into(),
            path: temp.path().join("redirected"),
        };
        let cloud = Favorite {
            name: "OneDrive 工作".into(),
            path: temp.path().join("corporate"),
        };
        let config = Explorer {
            home: false,
            gallery: false,
            linux: false,
            known: vec![known.clone(), known.clone()],
        };
        app.system.available = true;
        app.system.locations = vec![
            Location::Explorer(config.clone()),
            Location::Cloud(cloud.clone()),
        ];
        let links = |app: &Desktop, id: &str| {
            sections(app, &Default::default())
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
                .links
        };
        assert!(links(&app, "common").is_empty());
        assert_eq!(links(&app, "network").len(), 1);
        assert!(
            sections(&app, &Default::default())
                .iter()
                .all(|s| s.id != "explorer")
        );
        let entry = &links(&app, "cloud")[0];
        assert!(entry.visible(&app.profile));
        app.profile
            .sidebar
            .toggle_visible(&format!("locations:{}", cloud.path.display()));
        assert!(!entry.visible(&app.profile));
        app.profile.sidebar.toggle_visible(&entry.visibility_key());
        app.profile.favorites.push(cloud);
        assert!(!entry.visible(&app.profile));
        app.system.error = Some("offline".into());
        let shortcuts = links(&app, "common");
        assert_eq!(shortcuts.len(), 2);
        assert!(
            shortcuts
                .iter()
                .all(|l| l.tree_path().is_none() && l.folder_path().is_some())
        );
        let custom = app.profile.sidebar.add_group("项目").unwrap();
        app.profile
            .sidebar
            .set_group(&app.profile.favorites[0].path, &custom);
        assert!(links(&app, &custom)[0].tree_path().is_some());
        assert!(matches!(&shortcuts[1].action, Action::Go(path) if *path == known.path));
        assert!(shortcuts[1].bookmark().is_none());
        assert_eq!(app.profile.favorites.len(), 1);
        assert!(!app.system.writing());
        app.system.locations[0] = Location::Explorer(Explorer {
            home: true,
            gallery: true,
            linux: true,
            ..config
        });
        assert_eq!(links(&app, "network").len(), 2);
        assert_eq!(links(&app, "explorer").len(), 2);
        assert_eq!(links(&app, "locations")[0].title, "此电脑");
        assert!(
            sections(&app, &Default::default())
                .iter()
                .all(|s| s.id != "icloud")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_rows_are_separate_from_finder_pins_and_other_providers() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Desktop::load(dir.path().to_owned()).unwrap();
        let root = dir.path().join("Drive");
        let docs = root.join("Documents");
        app.system.locations = vec![
            Location::ICloud {
                root: root.clone(),
                documents: Some(docs.clone()),
                desktop: Some(root.join("Desktop")),
            },
            Location::Cloud(Favorite {
                name: "Other".into(),
                path: dir.path().join("other"),
            }),
        ];
        app.profile.favorites.push(Favorite {
            name: "应用程序".into(),
            path: "/Applications".into(),
        });
        let list = sections(&app, &Default::default());
        let personal = &list[0].links;
        assert_eq!(personal.iter().filter(|l| l.title == "应用程序").count(), 1);
        let cloud = &list[1];
        assert_eq!(cloud.id, "icloud");
        assert_eq!(
            cloud
                .links
                .iter()
                .map(|l| l.title.as_str())
                .collect::<Vec<_>>(),
            ["iCloud 云盘", "文稿", "桌面", "共享"]
        );
        assert!(cloud.links.iter().all(|l| l.bookmark().is_none()));
        assert!(matches!(&cloud.links[1].action,Action::Go(path) if *path==docs));
        assert!(matches!(cloud.links[3].action, Action::Finder(_)));
        assert_eq!(list[2].links.len(), 1);
        assert_eq!(list[2].links[0].title, "Other");
        app.profile.sidebar.toggle_visible("icloud:documents");
        assert!(!cloud.links[1].enabled(&app.profile));
        assert_eq!(app.profile.favorites.len(), 1);
        assert!(!app.system.writing());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn same_name_images_have_independent_settings_and_navigation() {
        let volume = |path: &str| Location::Volume {
            folder: Favorite {
                path: path.into(),
                name: "素材".to_owned(),
            },
            space: None,
            target: None,
        };
        let list = locations(&[
            Location::Computer("测试主机".into()),
            volume("/Volumes/素材"),
            volume("/Volumes/素材 1"),
            Location::Network,
        ]);
        let mut profile = Profile::default();
        assert_eq!(list.links[1].title, list.links[2].title);
        assert_eq!(list.links[1].path_hint.as_deref(), Some("/Volumes/素材"));
        assert_eq!(list.links[2].path_hint.as_deref(), Some("/Volumes/素材 1"));
        assert_ne!(list.links[1].key, list.links[2].key);
        assert!(matches!(&list.links[0].action,Action::Go(p) if p==Path::new("/Volumes")));
        assert!(matches!(&list.links[2].action,Action::Go(p) if p==Path::new("/Volumes/素材 1")));
        assert!(matches!(
            list.links[3].action,
            Action::Finder("Applications/Network.app")
        ));
        profile.sidebar.toggle_visible(&list.links[2].key);
        assert!(list.links[1].visible(&profile));
        assert!(!list.links[2].visible(&profile));
    }
}
