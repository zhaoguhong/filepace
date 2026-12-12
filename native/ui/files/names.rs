//! A middle ellipsis can hide the only difference between sequential shots
//! or revisions. Reserve the distinguishing run before truncating shared text.
//! This work is limited to visible labels and their immediate neighbours.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

fn differing<'a>(name: &'a str, other: &str) -> Option<(&'a str, &'a str, &'a str)> {
    if name == other {
        return None;
    }
    let head = name
        .graphemes(true)
        .zip(other.graphemes(true))
        .take_while(|(a, b)| a == b)
        .map(|(g, _)| g.len())
        .sum::<usize>();
    if head < 2 || head == name.len() {
        return None;
    }
    let tail = name[head..]
        .graphemes(true)
        .rev()
        .zip(other[head..].graphemes(true).rev())
        .take_while(|(a, b)| a == b)
        .map(|(g, _)| g.len())
        .sum::<usize>();
    let mut start = head;
    let mut end = name.len() - tail;
    if name.as_bytes()[start..end].iter().all(u8::is_ascii_digit) {
        let digit = |g: &&str| g.len() == 1 && g.as_bytes()[0].is_ascii_digit();
        start -= name[..start]
            .graphemes(true)
            .rev()
            .take_while(digit)
            .count();
        end += name[end..].graphemes(true).take_while(digit).count();
        if start == end || end - start > 16 {
            return None;
        }
    } else if name[start..end].graphemes(true).count() > 5 {
        return None;
    }
    if start == 0 || end == name.len() || name[end..].len() < 3 {
        return None;
    }
    Some((&name[..start], &name[start..end], &name[end..]))
}

pub(super) fn display_name<'a>(
    name: &str,
    neighbors: impl Iterator<Item = &'a str>,
    grid: bool,
) -> gpui::AnyElement {
    if name.len() >= 16
        && let Some((before, marker, after)) = neighbors
            .filter(|other| other.as_bytes().get(..2) == name.as_bytes().get(..2))
            .filter_map(|other| differing(name, other))
            .min_by_key(|(_, marker, _)| marker.len())
    {
        return row()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .when(grid, |el| el.justify_center())
            .child(div().min_w_0().truncate().child(before.to_owned()))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(gpui::relative(0.48))
                    .truncate()
                    .text_ellipsis_middle()
                    .child(marker.to_owned()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .child(after.to_owned()),
            )
            .into_any_element();
    }
    name.to_owned().into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_numbers_are_visible_even_when_the_shared_suffix_is_long() {
        for (name, other, expected) in [
            (
                "上海场发布图_07_社交平台_1200x630.png",
                "上海场发布图_08_社交平台_1200x630.png",
                "07",
            ),
            ("开场-2026-11-17-定稿.mov", "开场-2026-11-27-定稿.mov", "17"),
            ("item_9_delivery.jpg", "item_99_delivery.jpg", "9"),
            ("item_99_delivery.jpg", "item_9_delivery.jpg", "99"),
            ("导出_🧑🏻‍💻_原件.png", "导出_🧑🏽‍💻_原件.png", "🧑🏻‍💻"),
            ("方案_蓝色_十二月.pdf", "方案_红色_十二月.pdf", "蓝"),
        ] {
            let (left, marker, right) = differing(name, other).unwrap();
            assert_eq!(marker, expected);
            assert_eq!(format!("{left}{marker}{right}"), name);
        }
        assert!(differing("archive.zip", "archive.zip").is_none());
        assert!(differing("archive.zip", "different.jpg").is_none());
    }
}
