use dioxus::prelude::*;

const OVERSCAN: usize = 3;

pub(crate) fn visible_rows(
    len: usize,
    row_px: usize,
    top: usize,
    view: usize,
) -> std::ops::Range<usize> {
    let first = (top / row_px).min(len.saturating_sub(1));
    let visible = view.div_ceil(row_px) + 1;
    first.saturating_sub(OVERSCAN)
        ..(first + visible + OVERSCAN).min(len)
}

#[component]
pub(crate) fn VirtualModels(
    label: String,
    len: usize,
    #[props(default)] model_count: Option<usize>,
    row_px: usize,
    height: usize,
    row: Callback<usize, Element>,
) -> Element {
    let mut viewport = use_signal(|| (0, height));
    let (top, visible_height) = viewport();
    let range =
        visible_rows(len, row_px, top, visible_height);
    // При замене двух отступов WebKit успевает уменьшить scrollHeight и
    // сбрасывает scrollTop. Высота списка должна зависеть только от данных.
    let total = len * row_px;
    rsx! {
        div { class: "virtual-model-list", role: "region", "aria-label": label, tabindex: "0",
            "data-model-count": "{model_count.unwrap_or(len)}",
            style: "max-height:min({height}px, 43vh);overflow-y:auto;",
            onscroll: move |event| {
                let top = event.scroll_top().max(0.0) as usize;
                let view = usize::try_from(event.client_height()).ok().filter(|v| *v > 0).unwrap_or(height);
                if visible_rows(len, row_px, top, view) != visible_rows(len, row_px, viewport.peek().0, viewport.peek().1) {
                    viewport.set((top, view));
                }
            },
            div { role: "list", style: "position:relative;height:{total}px;",
                for index in range {
                    div {
                        key: "{index}",
                        class: "virtual-model-row",
                        role: "listitem",
                        "aria-posinset": index + 1,
                        "aria-setsize": len,
                        style: "position:absolute;inset-inline:0;top:{index * row_px}px;height:{row_px}px;",
                        {row.call(index)}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_catalog_mounts_only_a_small_window() {
        assert_eq!(visible_rows(1000, 60, 0, 300), 0..9);
        assert_eq!(
            visible_rows(1000, 60, 30_000, 300),
            497..509
        );
        assert_eq!(
            visible_rows(1000, 60, 59_700, 300),
            992..1000
        );
        assert_eq!(visible_rows(2, 60, 2000, 300), 0..2);
    }
}
