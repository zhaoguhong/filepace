use super::*;
use std::collections::BTreeSet;

/// Row identity is the stable index in an immutable report, never a position
/// in the filtered list. Filtering cannot leave invisible actions selected.
pub(in crate::ui) struct Rows {
    keys: Vec<String>,
    pub(super) images: std::sync::Arc<()>,
    pub(super) visible: Vec<usize>,
    pub(super) selected: BTreeSet<usize>,
    pub(super) scroll: UniformListScrollHandle,
}

impl Rows {
    pub(super) fn new(keys: Vec<String>) -> Self {
        Self {
            visible: (0..keys.len()).collect(),
            images: Default::default(),
            keys,
            selected: Default::default(),
            scroll: Default::default(),
        }
    }

    pub(super) fn filter(&mut self, text: &str, include: impl Fn(usize) -> bool) {
        let search = text.trim().to_lowercase();
        let matches = |i: usize| include(i) && self.keys[i].contains(&search);
        self.visible.clear();
        self.visible
            .extend((0..self.keys.len()).filter(|&i| matches(i)));
        self.selected.retain(|&i| matches(i));
        self.scroll = Default::default();
    }

    pub(super) fn toggle(&mut self, index: usize) {
        if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
    }
}

pub(super) fn virtual_rows(
    id: &'static str,
    count: usize,
    scroll: &UniformListScrollHandle,
    height: gpui::Pixels,
    render: impl Fn(&Files, usize, &Context<Files>) -> Option<Div> + 'static,
    cx: &Context<Files>,
) -> Div {
    if count == 0 {
        return col()
            .h(height)
            .items_center()
            .justify_center()
            .text_color(colors(cx).muted)
            .child("没有匹配的项目");
    }
    let list = gpui::uniform_list(
        id,
        count,
        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            range
                .filter_map(|i| render(this, i, cx))
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(scroll)
    .size_full();
    div()
        .relative()
        .w_full()
        .h(height)
        .flex_shrink_0()
        .overflow_hidden()
        .child(list)
        .child(gpui::component::scroll::Scrollbar::vertical(scroll).viewport_from_layout())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_full_reports_and_never_submits_hidden_checks() {
        let mut rows = Rows::new((0..10000).map(|i| format!("资料/复核-{i}.zip")).collect());
        rows.toggle(12);
        rows.toggle(9999);
        rows.filter("复核-9999.ZIP", |_| true);
        assert_eq!(rows.visible, [9999]);
        assert_eq!(rows.selected, BTreeSet::from([9999]));
        rows.filter("", |i| i < 500);
        assert!(rows.selected.is_empty());
        assert_eq!(rows.visible.len(), 500);
    }
}
