//! The definition picker's list (#740): the definitions of a name, drawn
//! above the bottom row as the command palette's list is, each with its
//! kind, its place, its qualified name when one has a parent (#796), and its
//! line.

use super::App;
use super::palette::list_height;
use crate::widgets::listmotion::keep_in_view;
use ratatui::prelude::{Buffer, Color, Line, Rect, Span, Style, Widget};
use ratatui::style::Modifier;
use ratatui::widgets::Clear;
use unicode_width::UnicodeWidthStr;

impl App<'_> {
    /// Draw the list at the bottom of `area`, the area above the bottom
    /// row. The chosen row is in reverse video, and the list scrolls to
    /// keep it in sight.
    pub(super) fn render_definitions(&mut self, area: Rect, buf: &mut Buffer) {
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let Some(picker) = prompt.definitions.as_mut() else {
            return;
        };
        let matching = picker.matching(&prompt.pattern);
        let height = list_height(matching.len(), area.height);
        if height == 0 {
            return;
        }
        let list = Rect {
            y: area.bottom() - height as u16,
            height: height as u16,
            ..area
        };
        Clear.render(list, buf);
        let Some(chosen) = picker.chosen(&matching) else {
            let dim = Style::default().fg(Color::DarkGray);
            let width = usize::from(list.width);
            buf.set_stringn(list.x + 1, list.y, "no definition matches", width, dim);
            return;
        };
        picker.top = keep_in_view(picker.top, chosen, height, matching.len());
        // The widths of all the definitions, so the columns stay in place
        // as the line filters the list.
        let kind_width = picker
            .choices
            .iter()
            .map(|choice| choice.kind.singular().len())
            .max()
            .unwrap_or(0);
        let place_width = picker
            .choices
            .iter()
            .map(|choice| choice.place.width())
            .max()
            .unwrap_or(0);
        let name_width = picker
            .choices
            .iter()
            .map(|choice| choice.name.width())
            .max()
            .unwrap_or(0);
        let shown = &matching[picker.top..picker.top + height];
        for (y, &index) in (list.y..).zip(shown) {
            let choice = &picker.choices[index];
            let pad = " ".repeat(place_width - choice.place.width());
            let name = if picker.qualified {
                let pad = " ".repeat(name_width - choice.name.width());
                format!("{}{pad}  ", choice.name)
            } else {
                String::new()
            };
            let line = Line::from(vec![
                Span::raw(format!(" {:kind_width$}  ", choice.kind.singular())),
                Span::raw(format!("{}{pad}  ", choice.place)),
                Span::raw(name),
                Span::raw(choice.text.as_str()),
            ]);
            buf.set_line(list.x, y, &line, list.width);
            if index == matching[chosen] {
                let row = Rect {
                    y,
                    height: 1,
                    ..list
                };
                buf.set_style(row, Style::default().add_modifier(Modifier::REVERSED));
            }
        }
    }
}
