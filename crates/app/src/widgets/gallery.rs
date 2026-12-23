//! A grid that only builds the rows on screen, so it stays smooth with thousands of items.

use iced::advanced::widget::Id;
use iced::widget::{Space, column, container, keyed_column, row, sensor};
use iced::{Element, Fill, Size};

use super::scroll;
use crate::state::grid::{Cells, Grid};

pub struct Gallery<'a, Message> {
    pub id: Id,
    pub grid: Grid,
    pub cells: Cells,
    pub count: usize,
    pub on_scroll: fn(f32) -> Message,
    pub on_resize: fn(Size) -> Message,
    /// Below the last row.
    pub end: Option<Element<'a, Message>>,
}

/// `item` builds the item with this index.
pub fn gallery<'a, Message: Clone + 'a>(
    gallery: Gallery<'a, Message>,
    item: impl Fn(usize) -> Element<'a, Message>,
) -> Element<'a, Message> {
    let Gallery { id, grid, cells, count, on_scroll, on_resize, end } = gallery;
    let slice = grid.slice(count, cells);
    let pitch = slice.cell.height + cells.gap;
    // The key keeps focus and hover with their row while rows come and go.
    let rows = slice.visible.clone().map(|line| {
        let items = (line * slice.columns..count.min((line + 1) * slice.columns)).map(|index| {
            container(item(index)).width(slice.cell.width).height(slice.cell.height).into()
        });
        (line, row(items).spacing(cells.gap).into())
    });
    let above = slice.visible.start as f32 * pitch;
    let below = (slice.rows - slice.visible.end) as f32 * pitch;
    let content = column![
        Space::new().height(cells.padding + above),
        container(keyed_column(rows).spacing(cells.gap)).padding([0.0, cells.padding]),
        Space::new().height(below),
        end,
        Space::new().height(cells.padding),
    ];
    let content = scroll(content)
        .id(id)
        .height(Fill)
        .on_scroll(move |viewport| on_scroll(viewport.absolute_offset().y));
    sensor(content).on_show(on_resize).on_resize(on_resize).into()
}
