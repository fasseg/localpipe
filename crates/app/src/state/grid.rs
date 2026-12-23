//! Which part of a long grid is on screen. Only that part is built and loads its pictures.

use std::ops::Range;

use iced::Size;

/// Where the user has scrolled to and how much room there is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub area: Size,
    pub offset: f32,
}

impl Default for Grid {
    fn default() -> Self {
        Self { area: Size::new(900.0, 700.0), offset: 0.0 }
    }
}

/// How the cells of a grid are sized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cells {
    pub min_width: f32,
    /// Height of what is below the picture.
    pub footer: f32,
    /// Height of the picture divided by its width.
    pub ratio: f32,
    pub gap: f32,
    /// Around the whole grid.
    pub padding: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slice {
    pub columns: usize,
    pub cell: Size,
    pub rows: usize,
    /// Rows to build, including one above and below what is visible.
    pub visible: Range<usize>,
}

impl Grid {
    pub fn slice(&self, count: usize, cells: Cells) -> Slice {
        let inner = (self.area.width - 2.0 * cells.padding).max(cells.min_width);
        let columns = (((inner + cells.gap) / (cells.min_width + cells.gap)) as usize).max(1);
        let width = ((inner - cells.gap * (columns - 1) as f32) / columns as f32).floor();
        let cell = Size::new(width, (width * cells.ratio).round() + cells.footer);
        let rows = count.div_ceil(columns);
        let pitch = cell.height + cells.gap;
        let offset = self.offset.clamp(0.0, self.max_offset(rows, pitch, cells));
        let first = ((offset - cells.padding) / pitch).floor().max(0.0) as usize;
        let last = ((offset + self.area.height - cells.padding) / pitch).ceil().max(0.0) as usize;
        let visible = first.saturating_sub(1).min(rows)..(last + 1).min(rows);
        Slice { columns, cell, rows, visible }
    }

    fn max_offset(&self, rows: usize, pitch: f32, cells: Cells) -> f32 {
        (rows as f32 * pitch - cells.gap + 2.0 * cells.padding - self.area.height).max(0.0)
    }

    /// Where to scroll so that item `index` is completely visible.
    pub fn reveal(&self, index: usize, count: usize, cells: Cells) -> Option<f32> {
        let Slice { columns, cell, .. } = self.slice(count, cells);
        let top = (index / columns) as f32 * (cell.height + cells.gap);
        let bottom = top + cell.height + 2.0 * cells.padding - self.area.height;
        if top < self.offset {
            Some(top)
        } else if bottom > self.offset {
            Some(bottom)
        } else {
            None
        }
    }
}

impl Slice {
    /// Items to build.
    pub fn items(&self, count: usize) -> Range<usize> {
        let end = |row: usize| (row * self.columns).min(count);
        end(self.visible.start)..end(self.visible.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELLS: Cells =
        Cells { min_width: 150.0, footer: 0.0, ratio: 1.0, gap: 10.0, padding: 20.0 };

    #[test]
    fn only_visible_rows_are_built() {
        let mut grid = Grid { area: Size::new(840.0, 600.0), offset: 0.0 };
        let slice = grid.slice(10_000, CELLS);
        assert_eq!((slice.columns, slice.rows), (5, 2_000));
        assert!(slice.items(10_000).len() <= 35, "{slice:?}");

        grid.offset = 100_000.0;
        let slice = grid.slice(10_000, CELLS);
        assert!(slice.visible.start > 500 && slice.items(10_000).len() <= 40, "{slice:?}");

        // After a filter has shortened the list, the old position is far too low.
        let slice = grid.slice(7, CELLS);
        assert_eq!(slice.items(7), 0..7);
        assert_eq!(grid.slice(0, CELLS).items(0), 0..0);
    }

    #[test]
    fn hidden_items_are_scrolled_into_view() {
        let grid = Grid { area: Size::new(840.0, 600.0), offset: 1_000.0 };
        assert!(grid.reveal(0, 1_000, CELLS) == Some(0.0));
        assert!(grid.reveal(999, 1_000, CELLS).unwrap() > 1_000.0);
        let visible = grid.slice(1_000, CELLS);
        let middle = (visible.visible.start + 3) * visible.columns;
        assert_eq!(grid.reveal(middle, 1_000, CELLS), None);
    }
}
