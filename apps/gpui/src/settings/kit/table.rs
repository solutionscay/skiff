//! Table indexes start at one. The header occupies the first row.
use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, Styled,
    base::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
    div, px, rgb,
};

use super::Col;
use crate::Workspace;

pub(in crate::settings) fn table(
    id: &'static str,
    columns: usize,
    header: TableRow,
    count: usize,
) -> Table {
    Table::new(id)
        .flex_none()
        .flex()
        .flex_col()
        .column_count(columns)
        .row_count(count + 1)
        .child(
            TableHeader::new("header")
                .flex_none()
                .flex()
                .flex_col()
                .child(header),
        )
}

pub(in crate::settings) fn body(rows: Vec<AnyElement>) -> TableBody {
    TableBody::new("body")
        .flex_none()
        .flex()
        .flex_col()
        .children(rows)
}

impl Workspace {
    pub(in crate::settings) fn settings_table(
        &self,
        id: &'static str,
        cols: &[(Col, &str)],
        rows: Vec<AnyElement>,
        count: usize,
    ) -> AnyElement {
        let t = self.tokens;
        let header = self
            .grid_line(TableRow::new("head", 1))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3))
            .children(cols.iter().enumerate().map(|(i, &(col, words))| {
                self.set_cell(
                    TableHead::new(("heading", i), i + 1),
                    col,
                    i == 0,
                    div()
                        .px(px(12.))
                        .truncate()
                        .child(words.to_owned())
                        .into_any_element(),
                )
            }));
        table(id, cols.len(), header, count)
            .child(body(rows))
            .into_any_element()
    }

    pub(in crate::settings) fn data_row(
        &self,
        index: usize,
        cols: &[Col],
        cells: Vec<AnyElement>,
    ) -> TableRow {
        self.grid_line(TableRow::new(("row", index), index))
            .children(
                cells
                    .into_iter()
                    .zip(cols)
                    .enumerate()
                    .map(|(i, (cell, &col))| {
                        self.set_cell(TableCell::new(("cell", i), i + 1), col, i == 0, cell)
                    }),
            )
    }

    pub(in crate::settings) fn grid_line<T: Styled>(&self, line: T) -> T {
        line.h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(self.tokens.rule))
            .text_size(px(13.))
    }
}
