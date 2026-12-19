//! Only the relationship between question locations leaves Filepace. Aliases
//! are local to a single request, independent of folder names or path hashes.
use super::*;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum HistoryScope {
    #[default]
    Recent,
    Here,
    Off,
}

pub(super) struct Prior<'a> {
    pub(super) turn: &'a Turn,
    other_folder: Option<usize>,
    other_pane: bool,
}

impl<'a> Prior<'a> {
    pub(super) fn collect(
        turns: &'a [Turn],
        scope: HistoryScope,
        root: &Path,
        side: usize,
    ) -> Vec<Self> {
        if scope == HistoryScope::Off {
            return Vec::new();
        }
        // Local actions and failed or stopped attempts don't displace a reply.
        let mut recent = turns
            .iter()
            .rev()
            .filter(|t| t.local.is_none() && t.error.is_none() && !t.answer.trim().is_empty())
            .take(3)
            // Restricting the preview must never introduce older questions.
            .filter(|t| scope != HistoryScope::Here || (t.directory == root && t.side == side))
            .collect::<Vec<_>>();
        recent.reverse();
        let mut folders = Vec::new();
        recent
            .into_iter()
            .map(|turn| {
                let other_folder = (turn.directory != root).then(|| {
                    let folder = turn.directory.as_path();
                    folders
                        .iter()
                        .position(|&f| f == folder)
                        .unwrap_or_else(|| {
                            folders.push(folder);
                            folders.len() - 1
                        })
                        + 1
                });
                Self {
                    turn,
                    other_folder,
                    other_pane: turn.side != side,
                }
            })
            .collect()
    }

    pub(super) fn elsewhere(&self) -> bool {
        self.other_folder.is_some() || self.other_pane
    }

    pub(super) fn location(&self) -> String {
        let mut label = self.other_folder.map_or_else(
            || "本轮目录".to_owned(),
            |index| format!("其他目录 {index}"),
        );
        if self.other_pane {
            label.push_str(" · 另一栏");
        }
        label
    }

    pub(super) fn request(&self) -> Value {
        json!({
            "location": self.location(),
            "user": self.turn.request(),
            "answer": self.turn.history_excerpt(),
        })
    }
}

impl Files {
    pub(super) fn prior_turns(&self, retry: bool) -> Vec<Prior<'_>> {
        let mut turns = self.chat.turns.as_slice();
        // A retry can go directly to the provider or via review. Both must
        // check the same history before the old answer is removed.
        if (retry || self.chat.busy())
            && let Some((_, earlier)) = turns.split_last()
        {
            turns = earlier;
        }
        Prior::collect(
            turns,
            self.chat.history,
            self.chat_root(),
            self.browser.active_pane,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_distinguish_same_named_directories_and_other_panes_without_paths() {
        let turns = [
            ("private/A/photos", 0),
            ("private/B/photos", 1),
            ("private/A/photos", 1),
        ]
        .map(|(path, side)| Turn {
            directory: path.into(),
            side,
            answer: "好的".into(),
            ..Default::default()
        });
        let recent = Prior::collect(
            &turns,
            HistoryScope::Recent,
            Path::new("private/C/photos"),
            0,
        );
        let sent = recent.iter().map(Prior::request).collect::<Vec<_>>();
        assert_eq!(sent[0]["location"], "其他目录 1");
        assert_eq!(sent[1]["location"], "其他目录 2 · 另一栏");
        assert_eq!(sent[2]["location"], "其他目录 1 · 另一栏");
        assert!(!json!(sent).to_string().contains("photos"));
        assert!(recent.iter().all(Prior::elsewhere));
        let here = Prior::collect(&turns, HistoryScope::Here, Path::new("private/A/photos"), 0);
        assert_eq!(here.len(), 1);
        assert!(!here[0].elsewhere());
        assert_eq!(here[0].request()["location"], "本轮目录");
        assert!(
            Prior::collect(&turns, HistoryScope::Off, Path::new("private/A/photos"), 0).is_empty()
        );
    }

    #[test]
    fn prior_turns_are_bounded_and_failed_and_local_turns_do_not_displace_answers() {
        let turns = (0..8)
            .map(|i| Turn {
                question: i.to_string(),
                answer: if i == 7 {
                    " ".into()
                } else {
                    "字".repeat(4000)
                },
                error: (i == 4).then(|| "已停止".into()),
                local: (i == 5 || i == 6).then(|| local::ResultCard::Message("本机".into())),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let prior = Prior::collect(&turns, HistoryScope::Recent, Path::new(""), 0);
        assert_eq!(prior.len(), 3);
        assert_eq!(prior[0].request()["user"]["question"], "1");
        assert_eq!(prior[2].request()["user"]["question"], "3");
        assert_eq!(
            prior[1].request()["answer"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            3000
        );
    }
}
