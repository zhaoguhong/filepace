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
    pub position: usize,
    pub title: String,
    pub icon: &'static str,
    pub path_hint: Option<String>,
    pub space: Option<VolumeSpace>,
    pub action: Action,
    #[cfg(target_os = "macos")]
    pub eject: Option<crate::favorites::eject::Target>,
}

impl Section {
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
            position: self.links.len(),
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
    pub fn height(&self) -> f32 {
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

    pub fn enabled(&self, profile: &Profile) -> bool {
        match self.bookmark() {
            Some(path) => profile.sidebar.favorite_visible(path),
            None => profile.sidebar.visible(&self.key),
        }
    }

    pub fn visible(&self, profile: &Profile) -> bool {
        if self.key.starts_with("locations:")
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
    #[cfg(target_os = "macos")]
    sections[0].push(
        "recents",
        "最近使用",
        "clock",
        Action::Finder("Applications/Recents.app"),
    );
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
    #[cfg(target_os = "macos")]
    {
        let cloud = finder_sections(&mut sections[0], profile, &app.system.locations);
        sections.push(cloud);
    }
    sections.push(locations);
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
        assert_eq!(ids, ["common", &id, "locations", "tags", "tools", "footer"]);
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
        let favorite = list[0]
            .links
            .iter()
            .find(|l| l.bookmark().is_some())
            .unwrap();
        assert_eq!(favorite.icon, "folder");
        assert_eq!(favorite.space, VolumeSpace::new(100, 40));
        let disk = &list.iter().find(|s| s.id == "locations").unwrap().links[0];
        assert!(!disk.visible(&app.profile));
        app.profile.sidebar.toggle_visible("common");
        assert!(disk.visible(&app.profile));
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
