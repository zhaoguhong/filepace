//! The agent can describe a search, literal rename rule, or numbered groups.
//! It cannot supply a path, a command, or the set of files to rename.
use super::*;
use chrono::{Datelike, Days, NaiveDate};
use serde::Deserialize;

pub(in crate::ui::chat) const INSTRUCTIONS: &str = r#"本机工具使用面板顶部显示的目录，默认跟随活动栏，也可固定。助手在独立临时目录中启动，不知道本机路径。priorTurns 按时间排列，location 表示各次提问相对本轮的目录和栏，其他目录的编号仅在本次请求内有效。可以沿用之前讨论的规则，但历史清单、选区和统计不是本轮实况。以 request 中的 scope、attachment 和 summary 为准。报告或单独引用的来源不一定是提问目录。
换位置后问“这边呢”等简短追问时，沿用最近相关问题的分析目标、统计口径和用户指定的格式，用本轮数据重新作答。除非用户要求比较，不混合两处的数据。缺少本轮数据时说明缺什么，不复用旧结果。
列表或选区概况只统计界面里显示的项目，不含文件名，不递归。搜索或筛选结果不代表整个文件夹。概况可用于分析类型和大小，逐项分组需要本轮清单，批量改名需要本轮已选项目。缺清单时建议点「附上所选」或「附上列表」，不要把历史行号用于本轮操作。
清理或空间问题先根据本轮 summary、目录分析和磁盘空间回答。区分目录逻辑大小和卷可用空间，不把样本当成完整列表。若缺容量，提示在输入框下方点眼睛图标打开「发送范围」，勾选「磁盘空间」。若要定位占用来源，提示勾选「整个目录摘要」，或用「智能诊断」后点「交给文件助手」。核对重复项可点「查找重复文件」。清单和 @ 引用可在「发送范围」补充属性和文件夹统计。不要要求用户手抄清单。
仅当用户要求搜索、批量改名或按清单分组，且信息足够时，先简短解释建议，再在最后单独写一行 FILEPACE 和一个 JSON 对象，不加代码围栏。只能选一种，不写命令或路径，不声称操作已完成。其他问题只回答文字。
搜索当前目录示例 FILEPACE {"action":"search","category":"videos","period":"last_month","over_mib":100}
搜索至少一个条件。query 是文件名包含的文字。category 只能是 folder/documents/images/videos/audio/archives/code/apps/other。大小只适用于文件，最小值 min_mib 或严格大于 over_mib，单位 MiB。时间按修改日期。相对时间优先用 days（含今天的最近 N 天）或 period（last_month/this_month/yesterday/today），由本机换算。指定日期用 date 和 until 表示起止日期（YYYY-MM-DD，含两端）。若用户想按下载日期找，说明只能用修改日期近似，建议在下载目录搜索。
批量改名只作用于用户选区。保留扩展名，不要追加扩展名。编号从 001 起，只允许 {n} 和 {name}。示例三选一：
FILEPACE {"action":"number","template":"归档-{n}-{name}"}
FILEPACE {"action":"replace","find":"草稿","replace":"定稿"}
FILEPACE {"action":"affix","prefix":"项目-","suffix":""}
按本轮 attachment 清单分组只用行号，summary 仅作参考且不参与编号，从 1 开始，每行恰好归入一组，不要猜测未提供的文件。示例 FILEPACE {"action":"organize","groups":[{"label":"合同","items":[1,3]},{"label":"发票","items":[2]}]}"#;

fn machine_line(line: &str) -> Option<&str> {
    let json = line.trim_start().strip_prefix("FILEPACE ")?.trim_start();
    json.starts_with('{').then_some(json)
}

fn split(answer: &str) -> Option<(&str, &str)> {
    let text = answer.trim_end();
    let (message, last) = text.rsplit_once('\n').unwrap_or(("", text));
    Some((message.trim_end(), machine_line(last)?))
}

pub(in crate::ui::chat) fn answer_text(answer: &str) -> &str {
    split(answer).map_or(answer, |(message, _)| message)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Group {
    pub label: String,
    pub items: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Proposal {
    Search(Filters),
    Number {
        template: String,
    },
    Replace {
        find: String,
        replace: String,
    },
    Affix {
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        suffix: String,
    },
    Organize {
        groups: Vec<Group>,
    },
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Filters {
    query: String,
    category: String,
    date: String,
    until: String,
    days: Option<u32>,
    period: Option<String>,
    min_mib: Option<f64>,
    over_mib: Option<f64>,
}

impl Filters {
    fn search(self, today: NaiveDate) -> Option<Search> {
        if self.query.chars().count() > 255
            || self.query.contains(['/', '\\', ':'])
            || self.query.chars().any(char::is_control)
            || [self.date.as_str(), self.until.as_str()]
                .iter()
                .any(|s| !s.is_empty() && s.len() != 10)
        {
            return None;
        }
        let (date, until) = match (self.period.as_deref(), self.days) {
            (None, None) => (self.date, self.until),
            _ if !self.date.is_empty() || !self.until.is_empty() => return None,
            (Some("today"), None) => (today.to_string(), today.to_string()),
            (Some("yesterday"), None) => {
                let yesterday = today.pred_opt()?.to_string();
                (yesterday.clone(), yesterday)
            }
            (Some("this_month"), None) => (today.with_day(1)?.to_string(), today.to_string()),
            (Some("last_month"), None) => {
                let end = today.with_day(1)?.pred_opt()?;
                (end.with_day(1)?.to_string(), end.to_string())
            }
            (None, Some(days @ 1..=36525)) => {
                let start = today.checked_sub_days(Days::new(u64::from(days - 1)))?;
                (start.to_string(), today.to_string())
            }
            _ => return None,
        };
        let size = match (self.min_mib, self.over_mib) {
            (None, None) => String::new(),
            (Some(n), None) => n.to_string(),
            (None, Some(n)) => format!(">{n}"),
            _ => return None,
        };
        let search = Search::new(crate::browser::SearchFields {
            query: self.query,
            category: self.category,
            date,
            until,
            size,
            exhaustive: false,
        })
        .ok()?;
        (!search.is_empty()).then_some(search)
    }
}

fn literal(value: &str) -> bool {
    value.chars().count() <= 100 && !matches!(value.trim(), "." | "..") && valid_characters(value)
}

fn valid_characters(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || "/\\:|*?<>\"{}".contains(c))
}

fn valid_template(template: &str) -> bool {
    template == template.trim()
        && template.chars().count() <= 100
        && (template.contains("{n}") || template.contains("{name}"))
        // Substitution must not splice nested tokens into a valid one.
        && valid_characters(&template.replace("{n}", "1").replace("{name}", "x"))
}

// Accept a single older plain-text suggestion, but send it through the same
// validation, source checks and preview as a structured numbering rule.
fn legacy_template(answer: &str) -> Option<&str> {
    let mut lines = answer.lines().filter_map(|line| {
        let line = line.trim();
        line.strip_prefix("改名模板：")
            .or_else(|| line.strip_prefix("改名模板:"))
    });
    let template = lines.next()?.trim().trim_matches('`');
    (lines.next().is_none() && valid_template(template)).then_some(template)
}

fn valid_partition(groups: &mut [Group], count: usize) -> bool {
    if !(1..=20).contains(&count) || groups.is_empty() || groups.len() > count {
        return false;
    }
    let mut seen = vec![false; count];
    let mut labels = std::collections::HashSet::new();
    for group in groups {
        let label = group.label.trim();
        if label.is_empty() || !literal(label) || !labels.insert(label) || group.items.is_empty() {
            return false;
        }
        group.items.sort_unstable();
        for &number in &group.items {
            if !(1..=count).contains(&number) || seen[number - 1] {
                return false;
            }
            seen[number - 1] = true;
        }
    }
    seen.iter().all(|v| *v)
}

pub(super) enum Plan {
    Search(Box<Search>),
    Rename(BatchRule),
    Organize(Vec<Group>),
    Invalid,
}

impl Plan {
    pub(super) fn read(answer: &str, count: usize, today: NaiveDate) -> Option<Self> {
        let Some((message, json)) = split(answer) else {
            if answer.lines().any(|l| machine_line(l).is_some()) {
                return Some(Self::Invalid);
            }
            return legacy_template(answer).map(|s| Self::Rename(BatchRule::number(s.into())));
        };
        if json.len() > 8192 || message.lines().any(|l| machine_line(l).is_some()) {
            return Some(Self::Invalid);
        }
        Some(match serde_json::from_str::<Proposal>(json) {
            Ok(Proposal::Search(filters)) => filters
                .search(today)
                .map(Box::new)
                .map_or(Self::Invalid, Self::Search),
            Ok(Proposal::Number { template }) if valid_template(&template) => {
                Self::Rename(BatchRule::number(template))
            }
            Ok(Proposal::Replace { find, replace })
                if !find.is_empty() && find != replace && literal(&find) && literal(&replace) =>
            {
                Self::Rename(BatchRule::replace(find, replace))
            }
            Ok(Proposal::Affix { prefix, suffix })
                if !(prefix.is_empty() && suffix.is_empty())
                    && literal(&prefix)
                    && literal(&suffix) =>
            {
                Self::Rename(BatchRule::affix(prefix, suffix))
            }
            Ok(Proposal::Organize { mut groups }) if !groups.is_empty() => {
                if valid_partition(&mut groups, count) {
                    Self::Organize(groups)
                } else {
                    Self::Invalid
                }
            }
            _ => Self::Invalid,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(json: &str) -> Plan {
        Plan::read(
            &format!("先看看预览。\nFILEPACE {json}"),
            3,
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn only_single_literal_filename_templates_are_suggested() {
        assert!(valid_template("{n}.{name}"));
        assert_eq!(
            legacy_template("建议先编号。\n改名模板：归档-{n}-{name}"),
            Some("归档-{n}-{name}")
        );
        for answer in [
            "改名模板：../{name}",
            "改名模板：{name}:a",
            "改名模板：xx",
            "改名模板：{n}-{other}",
            "改名模板：{na{n}me}",
            "改名模板：{n}\n改名模板：{name}",
        ] {
            assert!(legacy_template(answer).is_none(), "{answer}");
        }
    }

    #[test]
    fn suggestions_resolve_local_calendar_month_day_size_and_category() {
        let Plan::Search(search) =
            read(r#"{"action":"search","category":"videos","period":"last_month","over_mib":100}"#)
        else {
            panic!()
        };
        let fields = search.fields();
        assert_eq!(fields.date, "2024-02-01");
        assert_eq!(fields.until, "2024-02-29");
        assert_eq!(fields.size, ">100");
        assert_eq!(fields.category, "videos");
        assert!(!fields.exhaustive);
        let Plan::Search(search) =
            read(r#"{"action":"search","days":7,"query":"发票","min_mib":0.75}"#)
        else {
            panic!()
        };
        assert_eq!(
            search.to_string(),
            "发票 · 2024-02-24 至 2024-03-01 · ≥ 0.75 MiB"
        );
    }

    #[test]
    fn machine_lines_stay_out_of_answers_and_invalid_objects_do_not_produce_actions() {
        let reply = "按项目整理。\nFILEPACE {\"action\":\"search\",\"category\":\"images\"}\n";
        assert_eq!(answer_text(reply), "按项目整理。");
        assert_eq!(answer_text("FILEPACE 的用法"), "FILEPACE 的用法");
        assert!(matches!(
            Plan::read(&reply.repeat(2), 3, NaiveDate::default()),
            Some(Plan::Invalid)
        ));
        for s in [
            r#"{"action":"search","query":"照片","path":"/"}"#,
            r#"{"action":"search","query":"../private"}"#,
            r#"{"action":"search","category":"system"}"#,
            r#"{"action":"search","days":0}"#,
            r#"{"action":"search","period":"last_month","days":10}"#,
            r#"{"action":"search","date":"2026-02-29"}"#,
            r#"{"action":"search","date":"2026-02-01","until":"2025-01-01"}"#,
            r#"{"action":"search","category":"folder","min_mib":0.1}"#,
            r#"{"action":"search","over_mib":-1}"#,
            r#"{"action":"search","min_mib":1,"over_mib":2}"#,
            r#"{"action":"search","query":""}"#,
            r#"{"action":"number","template":"../{name}"}"#,
            r#"{"action":"number","template":"abc{evil}"}"#,
            r#"{"action":"number","template":"{na{n}me}"}"#,
            r#"{"action":"number","template":"{n}","path":"abc"}"#,
            r#"{"action":"affix","prefix":"../","suffix":""}"#,
            r#"{"action":"replace","find":"","replace":"x"}"#,
            r#"{"action":"move","to":"x"}"#,
            r#"{"action":"organize","groups":[{"label":"资料","items":[0,1,2]}]}"#,
            r#"{"action":"organize","groups":[{"label":"资料","items":[1,2,4]}]}"#,
            r#"{"action":"organize","groups":[{"label":"资料","items":[1,2]},{"label":"图","items":[2,3]}]}"#,
            r#"{"action":"organize","groups":[{"label":"资料","items":[1,2]}]}"#,
            r#"{"action":"organize","groups":[{"label":"../","items":[1,2,3]}]}"#,
        ] {
            assert!(matches!(read(s), Plan::Invalid), "{s}");
        }
    }

    #[test]
    fn all_rename_rules_reuse_native_preview_semantics_and_groups_use_row_numbers() {
        for (input, expected) in [
            (
                r#"{"action":"number","template":"{n}-{name}"}"#,
                "003-草稿.pdf",
            ),
            (
                r#"{"action":"replace","find":"草稿","replace":"定稿"}"#,
                "定稿.pdf",
            ),
            (
                r#"{"action":"affix","prefix":"文件-","suffix":"-终"}"#,
                "文件-草稿-终.pdf",
            ),
            (r#"{"action":"affix","prefix":"项目-"}"#, "项目-草稿.pdf"),
        ] {
            let Plan::Rename(rule) = read(input) else {
                panic!()
            };
            assert_eq!(
                rule.target(Path::new("草稿.pdf"), false, 2).unwrap(),
                expected
            );
        }
        let Plan::Organize(groups) = read(
            r#"{"action":"organize","groups":[{"label":"发票","items":[3,1]},{"label":"合同","items":[2]}]}"#,
        ) else {
            panic!()
        };
        assert_eq!(groups[0].items, [1, 3]);
    }
}
