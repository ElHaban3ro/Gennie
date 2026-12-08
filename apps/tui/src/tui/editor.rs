use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    widgets::Paragraph,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Editor {
    pub text: String,
    cursor: usize,
}

impl Editor {
    pub fn new(text: String) -> Self {
        Self { text, cursor: 0 }
    }

    pub fn paste(&mut self, text: &str, multiline: bool) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control() || (multiline && *c == '\n'))
            .collect();
        self.text.insert_str(self.cursor, &clean);
        let end = self.cursor + clean.len();
        self.cursor = self
            .text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .find(|&index| index >= end)
            .unwrap_or(self.text.len());
    }

    pub fn key(&mut self, key: KeyEvent, multiline: bool) {
        let previous = || {
            self.text[..self.cursor]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(index, _)| index)
        };
        let next = || {
            self.cursor
                + self.text[self.cursor..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        };
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i);
        match key.code {
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.paste(c.encode_utf8(&mut [0; 4]), multiline);
            }
            KeyCode::Enter if multiline => self.paste("\n", true),
            KeyCode::Backspace => {
                let previous = previous();
                self.text.drain(previous..self.cursor);
                self.cursor = previous;
            }
            KeyCode::Delete => {
                let next = next();
                self.text.drain(self.cursor..next);
            }
            KeyCode::Left => self.cursor = previous(),
            KeyCode::Right => self.cursor = next(),
            KeyCode::Home => self.cursor = start,
            KeyCode::End => self.cursor = end,
            KeyCode::Up if start > 0 => {
                let prev = self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1);
                self.cursor =
                    prev + column(&self.text[prev..start - 1], &self.text[start..self.cursor]);
            }
            KeyCode::Down if end < self.text.len() => {
                let below = self.text[end + 1..].split('\n').next().unwrap_or_default();
                self.cursor = end + 1 + column(below, &self.text[start..self.cursor]);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => self.cursor = 0,
            KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.cursor = self.text.len()
            }
            _ => {}
        }
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, focused: bool) {
        if area.is_empty() {
            return;
        }
        let width = usize::from(area.width);
        let mut rows = vec![String::new()];
        let mut x = 0;
        let mut cursor = (0, 0);
        for (index, grapheme) in self
            .text
            .grapheme_indices(true)
            .chain([(self.text.len(), "")])
        {
            let cells = grapheme.width();
            if x + cells > width || x == width {
                rows.push(String::new());
                x = 0;
            }
            if index == self.cursor {
                cursor = (x, rows.len() - 1);
            }
            if grapheme == "\n" {
                rows.push(String::new());
                x = 0;
            } else {
                rows.last_mut().expect("fila inicial").push_str(grapheme);
                x += cells;
            }
        }
        let offset = cursor.1.saturating_sub(usize::from(area.height) - 1);
        frame.render_widget(Paragraph::new(rows[offset..].join("\n")), area);
        if focused {
            frame.set_cursor_position(Position::new(
                area.x + (cursor.0 as u16).min(area.width - 1),
                area.y + (cursor.1 - offset) as u16,
            ));
        }
    }
}

fn column(line: &str, before: &str) -> usize {
    line.grapheme_indices(true)
        .nth(before.graphemes(true).count())
        .map_or(line.len(), |(i, _)| i)
}
