use super::*;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) const HELP: &str = "\
Ctrl+K  Abrir secciones y opciones
Ctrl+F  Buscar en el panel lateral
Tab / Mayús+Tab  Cambiar de panel
Flechas y RePág/AvPág  Navegar por listas e historial
Intro  Abrir selección o enviar desde el compositor
Ctrl+J  Nueva línea en un mensaje
Ctrl+N  Nueva conversación
Ctrl+X  Detener respuesta
Ctrl+S  Guardar edición
Esc  Volver o cancelar
Ctrl+Q  Salir

En el historial, ← → selecciona un mensaje. Desde Opciones puedes citarlo,
consultar sus referencias o cargar mensajes anteriores.";

const RAIL: Color = Color::Rgb(32, 33, 36);
const CANVAS: Color = Color::Rgb(36, 38, 44);
const SIDEBAR: Color = Color::Rgb(40, 42, 46);
const SURFACE: Color = Color::Rgb(54, 56, 59);
const RULE: Color = Color::Rgb(69, 71, 76);
const TEXT: Color = Color::Rgb(232, 233, 237);
const MUTED: Color = Color::Rgb(169, 172, 180);
const HONEY: Color = Color::Rgb(65, 59, 44);
const ACCENT: Color = Color::Rgb(239, 212, 146);
const LINK: Color = Color::Rgb(156, 201, 236);
const ERROR: Color = Color::Rgb(247, 170, 166);
const NORMAL: Style = Style::new().fg(TEXT);
const DIM: Style = Style::new().fg(MUTED);
const BOLD: Style = NORMAL.add_modifier(Modifier::BOLD);
const SELECTED: Style = BOLD.bg(SURFACE);
const ACTION: Style = Style::new()
    .fg(ACCENT)
    .bg(HONEY)
    .add_modifier(Modifier::BOLD);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    Page(Page),
    Model(&'static str),
    Menu,
    EditSettings,
    FormField(usize),
    NewChat,
    Browser,
    Search,
    Sessions,
    Focus(Focus),
    Row(usize),
    Composer,
    Older,
    MenuItem(usize),
    ModalClose,
    ModalConfirm,
    ModalSave,
    ModalBody,
}

fn safe(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

fn clipped(text: &str, width: u16) -> String {
    let width = usize::from(width);
    let mut used = 0;
    let mut result = String::new();
    for part in text.graphemes(true) {
        let cells = part.width();
        if used + cells > width {
            if width > 0 {
                if used == width
                    && let Some((index, _)) = result.grapheme_indices(true).next_back()
                {
                    result.truncate(index);
                }
                result.push('…');
            }
            break;
        }
        result.push_str(part);
        used += cells;
    }
    result
}

fn inset(area: Rect, x: u16, y: u16) -> Rect {
    let [x, y] = [x.min(area.width / 2), y.min(area.height / 2)];
    Rect::new(
        area.x + x,
        area.y + y,
        area.width - 2 * x,
        area.height - 2 * y,
    )
}

fn centered(area: Rect, max: u16) -> Rect {
    let width = area.width.min(max);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y,
        width,
        area.height,
    )
}

fn fill(frame: &mut Frame, area: Rect, background: Color) {
    frame.render_widget(Block::new().style(NORMAL.bg(background)), area);
}

fn rule(frame: &mut Frame, area: Rect) {
    frame.render_widget(
        Paragraph::new("─".repeat(area.width.into())).style(Style::new().fg(RULE)),
        area,
    );
}

fn scrolled(frame: &mut Frame, area: Rect, paragraph: Paragraph<'_>, scroll: &mut u16) {
    if area.is_empty() {
        return;
    }
    let max = paragraph
        .line_count(area.width)
        .saturating_sub(usize::from(area.height));
    *scroll = (*scroll).min(u16::try_from(max).unwrap_or(u16::MAX));
    frame.render_widget(paragraph.scroll((*scroll, 0)), area);
}

impl App {
    fn target(&mut self, area: Rect, hit: Hit) {
        if !area.is_empty() {
            self.targets.push((area, hit));
        }
    }

    fn button(&mut self, frame: &mut Frame, area: Rect, label: &str, style: Style, action: Hit) {
        frame.render_widget(
            Paragraph::new(label)
                .alignment(Alignment::Center)
                .style(style),
            area,
        );
        self.target(area, action);
    }

    pub(super) fn draw(&mut self, frame: &mut Frame) {
        self.targets.clear();
        let area = frame.area();
        fill(frame, area, CANVAS);
        if area.width < 27 || area.height < 10 {
            frame.render_widget(
                Paragraph::new("Amplía el terminal · Ctrl+Q salir").style(DIM),
                area,
            );
            return;
        }
        let [rail, main] =
            Layout::horizontal([Constraint::Length(5), Constraint::Min(1)]).areas(area);
        self.draw_rail(frame, rail);
        let wide = main.width >= 77;
        if wide {
            let sidebar = (main.width / 4).clamp(24, 37);
            let [list, detail] =
                Layout::horizontal([Constraint::Length(sidebar), Constraint::Min(1)]).areas(main);
            self.draw_list(frame, list);
            self.draw_main(frame, detail);
        } else if self.focus == Focus::List {
            let [list, status] =
                Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(main);
            self.draw_list(frame, list);
            self.draw_status(frame, inset(status, 2, 0));
        } else {
            self.draw_main(frame, main);
        }
        self.draw_modal(frame, main);
    }

    fn draw_rail(&mut self, frame: &mut Frame, area: Rect) {
        fill(frame, area, RAIL);
        frame.render_widget(
            Paragraph::new("◉").style(BOLD).alignment(Alignment::Center),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
        let step = if area.height >= 16 { 2 } else { 1 };
        let start = if step == 2 {
            (area.height.saturating_sub(12) / 2).max(3)
        } else {
            2
        };
        for (i, (page, glyph)) in Page::ALL
            .into_iter()
            .zip(["◫", "▣", "◇", "▤", "⚙"])
            .enumerate()
        {
            let y = if page == Page::Settings {
                area.bottom() - 2
            } else {
                area.y + start + i as u16 * step
            };
            let slot = Rect::new(area.x + 1, y, area.width - 2, 1);
            let style = if page == self.page { SELECTED } else { DIM };
            self.button(frame, slot, glyph, style, Hit::Page(page));
        }
        if area.height >= 24 {
            let models: Vec<_> = self
                .snapshot
                .models
                .iter()
                .map(|model| {
                    let (id, glyph) = match model.model {
                        api::LocalModel::Laya => ("Laya", "◌"),
                        api::LocalModel::Voice => ("Kokoro", "♫"),
                        api::LocalModel::Dictation => ("Nemotron", "♩"),
                    };
                    (id, glyph, model.state)
                })
                .collect();
            for (index, (id, glyph, state)) in models.into_iter().enumerate() {
                let y = area.bottom() - 4 - (2 - index.min(2)) as u16 * 2;
                let slot = Rect::new(area.x, y, area.width, 1);
                let color = match state {
                    api::ModelState::Ready => ACCENT,
                    api::ModelState::Failed => ERROR,
                    _ => MUTED,
                };
                self.button(frame, slot, glyph, DIM.fg(color), Hit::Model(id));
            }
        }
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        fill(frame, area, SIDEBAR);
        self.target(area, Hit::Focus(Focus::List));
        let area = inset(area, 2, 0);
        let [header, divider, search, body] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(1),
        ])
        .areas(area);
        let active = self.focus == Focus::List && self.modal.is_none();
        frame.render_widget(
            Paragraph::new(self.page.label()).style(if active { BOLD } else { DIM }),
            Rect::new(header.x, header.y + 1, header.width, 1),
        );
        rule(frame, divider);
        let search = Rect::new(search.x, search.y, search.width, 1);
        fill(frame, search, SURFACE);
        self.target(search, Hit::Search);
        let field = inset(search, 1, 0);
        if self.filter.text.is_empty() && !self.filtering {
            let label = if self.page == Page::Chat {
                "Buscar conversaciones…"
            } else {
                "Buscar…"
            };
            frame.render_widget(
                Paragraph::new(clipped(label, field.width)).style(DIM),
                field,
            );
        } else {
            self.filter.draw(frame, field, self.filtering && active);
        }
        let body = if self.page == Page::Chat && body.height >= 7 {
            let [assistant, _, title, rows] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
            ])
            .areas(body);
            let name = self.assistant_name();
            let preview = self
                .messages
                .last()
                .map(|msg| {
                    if msg.message.speaker == "user" {
                        safe(&msg.message.text)
                    } else {
                        plain_markdown(&msg.message.text)
                    }
                })
                .unwrap_or_else(|| "Escribe un mensaje para empezar.".into());
            let card = vec![
                Line::styled(
                    clipped(&format!("🐧 {}", safe(name)), assistant.width),
                    BOLD,
                ),
                Line::styled(
                    clipped(&safe(&preview).replace('\n', " "), assistant.width),
                    DIM,
                ),
            ];
            frame.render_widget(Paragraph::new(card).style(NORMAL.bg(SURFACE)), assistant);
            self.target(assistant, Hit::Focus(Focus::Input));
            let label = if self.sessions_visible {
                "▾ Conversaciones"
            } else {
                "▸ Conversaciones"
            };
            frame.render_widget(
                Paragraph::new(clipped(label, title.width)).style(DIM),
                title,
            );
            self.target(title, Hit::Sessions);
            if !self.sessions_visible {
                return;
            }
            rows
        } else {
            body
        };
        let rows = self.rows();
        if rows.is_empty() {
            let text = if self.filter.text.is_empty() {
                "Sin elementos"
            } else {
                "Sin resultados"
            };
            frame.render_widget(Paragraph::new(text).style(DIM), body);
            return;
        }
        let selected = self.selected.min(rows.len() - 1);
        let stride = if self.page == Page::Chat && body.height >= 4 {
            2
        } else {
            1
        };
        let count = usize::from(body.height / stride);
        let offset = selected.saturating_sub(count.saturating_sub(1));
        for (visible, row) in rows.iter().skip(offset).take(count).enumerate() {
            let index = offset + visible;
            let selected = index == selected;
            let shown =
                if row.kind == RowKind::Chat && self.snapshot.active_id.as_ref() == Some(&row.id) {
                    "●"
                } else if selected {
                    "›"
                } else {
                    " "
                };
            let field = Rect::new(body.x, body.y + visible as u16 * stride, body.width, stride);
            let label = if row.kind == RowKind::Chat {
                row.label.strip_suffix("  [activa]").unwrap_or(&row.label)
            } else {
                &row.label
            };
            let text = clipped(
                &format!("{shown} {}", safe(label).replace('\n', " ")),
                field.width,
            );
            frame.render_widget(
                Paragraph::new(text).style(if selected { SELECTED } else { NORMAL }),
                field,
            );
            if stride == 2 {
                let preview = plain_markdown(row.data["último mensaje"].as_str().unwrap_or(""));
                frame.render_widget(
                    Paragraph::new(clipped(
                        &safe(&preview).replace('\n', " "),
                        field.width.saturating_sub(2),
                    ))
                    .style(DIM),
                    Rect::new(field.x + 2, field.y + 1, field.width.saturating_sub(2), 1),
                );
            }
            self.target(field, Hit::Row(index));
        }
    }

    fn assistant_name(&self) -> &str {
        self.snapshot
            .assistant_profile
            .as_ref()
            .map_or("Gennie", |p| p.name.as_str())
    }

    fn draw_main(&mut self, frame: &mut Frame, area: Rect) {
        let chat = self.page == Page::Chat;
        let composer_height = if chat {
            let usable = usize::from(area.width.min(108).saturating_sub(24).max(1));
            let rows: usize = self
                .draft
                .text
                .split('\n')
                .map(|line| line.width().div_ceil(usable).max(1))
                .sum();
            let quote = usize::from(self.quote.is_some());
            2 + (rows + quote).clamp(1, if area.height >= 18 { 4 } else { 2 }) as u16
        } else {
            0
        };
        let [header, divider, body, composer, status] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(composer_height),
            Constraint::Length(2),
        ])
        .areas(area);
        self.draw_header(frame, Rect::new(header.x, header.y + 1, header.width, 1));
        rule(frame, divider);
        let body = centered(inset(body, 2, 0), if chat { 108 } else { 96 });
        self.detail_height = body.height.max(1);
        self.target(body, Hit::Focus(Focus::Detail));
        let body = if self.page == Page::Settings
            && let Some((label, _)) = self.primary_setting()
        {
            let (fields, buttons) = if self
                .selected_row()
                .is_some_and(|row| row.id == "plugin_builder")
            {
                let [buttons, fields] =
                    Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(body);
                (fields, buttons)
            } else {
                let [fields, buttons] =
                    Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(body);
                (fields, buttons)
            };
            let width = label
                .width()
                .saturating_add(2)
                .min(usize::from(buttons.width)) as u16;
            let button = Rect::new(buttons.x, buttons.y, width, buttons.height);
            self.button(
                frame,
                button,
                &clipped(&label, width),
                ACTION,
                Hit::EditSettings,
            );
            fields
        } else {
            body
        };
        self.draw_detail(frame, body);
        if chat {
            let composer = centered(inset(composer, 2, 0), 108);
            self.draw_input(frame, composer);
        }
        self.draw_status(frame, centered(inset(status, 2, 0), 108));
    }

    fn draw_header(&mut self, frame: &mut Frame, area: Rect) {
        let area = inset(area, 2, 0);
        let chat = self.page == Page::Chat;
        let actions = if area.width >= 52 {
            26
        } else if area.width >= 33 {
            19
        } else {
            9
        };
        let [title, buttons] =
            Layout::horizontal([Constraint::Min(1), Constraint::Length(actions)]).areas(area);
        let value = if chat {
            format!("🐧 {}", safe(self.assistant_name()))
        } else {
            self.selected_row()
                .map_or_else(|| self.page.label().to_owned(), |row| safe(&row.label))
        };
        frame.render_widget(
            Paragraph::new(clipped(&value, title.width)).style(BOLD),
            title,
        );
        let mut end = buttons.right();
        self.button(
            frame,
            Rect::new(end - 9, buttons.y, 9, 1),
            "Opciones",
            SELECTED,
            Hit::Menu,
        );
        end -= 10;
        if chat && actions >= 19 {
            self.button(
                frame,
                Rect::new(end - 8, buttons.y, 8, 1),
                "+ Nuevo",
                DIM,
                Hit::NewChat,
            );
            end -= 9;
        }
        if chat && actions >= 26 {
            self.button(
                frame,
                Rect::new(end - 6, buttons.y, 6, 1),
                "Web",
                DIM,
                Hit::Browser,
            );
        }
    }

    fn draw_detail(&mut self, frame: &mut Frame, mut area: Rect) {
        if self.page == Page::Chat {
            if self.before.is_some() && area.height > 3 {
                let [paging, timeline] =
                    Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
                self.button(
                    frame,
                    centered(paging, 24),
                    "Mensajes anteriores",
                    DIM,
                    Hit::Older,
                );
                area = timeline;
            }
            let (lines, anchor) = self.chat_lines(area.width);
            if self.anchor_message
                && let Some(anchor) = anchor
            {
                self.scroll = u16::try_from(anchor).unwrap_or(u16::MAX);
            } else if self.follow_chat {
                self.scroll = u16::MAX;
            }
            self.anchor_message = false;
            let height = u16::try_from(lines.len()).unwrap_or(u16::MAX);
            if height < area.height {
                let pad = if self.messages.is_empty() {
                    (area.height - height) / 2
                } else {
                    area.height - height
                };
                area = Rect::new(area.x, area.y + pad, area.width, area.height - pad);
            }
            scrolled(
                frame,
                area,
                Paragraph::new(lines).style(NORMAL),
                &mut self.scroll,
            );
            return;
        }
        self.draw_record(frame, area);
    }

    fn draw_input(&mut self, frame: &mut Frame, area: Rect) {
        let active = self.focus == Focus::Input && self.modal.is_none();
        let button = if self.snapshot.live_active {
            "Finalizar voz"
        } else if self.snapshot.turn.as_ref().is_some_and(|t| t.stopping) {
            "Deteniendo…"
        } else if self.snapshot.turn.is_some() {
            "Detener ■"
        } else {
            "Enviar ↵"
        };
        let shell = Block::bordered()
            .border_type(BorderType::Rounded)
            .style(NORMAL.bg(SURFACE))
            .border_style(Style::new().fg(if active { ACCENT } else { RULE }));
        let inner = shell.inner(area);
        frame.render_widget(shell, area);
        self.target(area, Hit::Focus(Focus::Input));
        let [mut input, controls] = Layout::horizontal([
            Constraint::Min(1),
            Constraint::Length((button.width() + 2) as u16),
        ])
        .areas(inner);
        let enabled =
            self.pending.is_none() && self.sent.is_none() && !self.draft.text.trim().is_empty();
        let actionable = self.snapshot.live_active || self.snapshot.turn.is_some() || enabled;
        self.button(
            frame,
            Rect::new(
                controls.x,
                controls.y + controls.height.saturating_sub(1),
                controls.width,
                controls.height.min(1),
            ),
            button,
            if actionable { ACTION } else { DIM.bg(SURFACE) },
            Hit::Composer,
        );
        input = inset(input, 1, 0);
        if self.snapshot.live_active {
            frame.render_widget(
                Paragraph::new(safe(&self.snapshot.connection)).style(DIM),
                input,
            );
            return;
        }
        if input.height >= 2
            && let Some((_, text)) = &self.quote
        {
            let [quote, editor] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(input);
            frame.render_widget(
                Paragraph::new(clipped(
                    &format!("│ {}", safe(text).replace('\n', " ")),
                    quote.width,
                ))
                .style(DIM),
                quote,
            );
            input = editor;
        }
        if self.draft.text.is_empty() {
            frame.render_widget(Paragraph::new("Escribe un mensaje…").style(DIM), input);
            if active && !input.is_empty() {
                frame.set_cursor_position((input.x, input.y));
            }
        } else {
            self.draft
                .draw(frame, input, active && self.can_edit_draft());
        }
    }

    fn draw_status(&self, frame: &mut Frame, area: Rect) {
        let [status, keys] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
        let (text, style) = if !self.status.is_empty() {
            (
                self.status.as_str(),
                if self.pending.is_some() {
                    DIM
                } else {
                    NORMAL.fg(ERROR)
                },
            )
        } else if let Some(error) = &self.snapshot.error {
            (error.as_str(), NORMAL.fg(ERROR))
        } else if let Some(confirmation) = &self.snapshot.confirmation {
            (confirmation.as_str(), NORMAL)
        } else if self.page == Page::Settings
            && self.selected_row().is_some_and(|row| row.id == "dictation")
        {
            (self.snapshot.dictation_status.as_str(), DIM)
        } else if self.snapshot.busy && !self.snapshot.live_active {
            ("Gennie está respondiendo…", DIM)
        } else if self.page == Page::Chat {
            (self.snapshot.connection.as_str(), DIM)
        } else {
            ("", DIM)
        };
        frame.render_widget(
            Paragraph::new(clipped(&safe(text).replace('\n', " "), status.width)).style(style),
            status,
        );
        let hint = if let Some(Hit::Page(page)) = self.hover.filter(|_| self.modal.is_none()) {
            page.label()
        } else if let Some(Hit::Model(name)) = self.hover.filter(|_| self.modal.is_none()) {
            name
        } else if self.focus == Focus::Input && self.page == Page::Chat {
            if keys.width >= 57 {
                "Intro Enviar · Ctrl+J Nueva línea · Ctrl+K Opciones"
            } else {
                "Intro Enviar · Ctrl+K Opciones"
            }
        } else if keys.width >= 55 {
            "Ctrl+K Opciones · Ctrl+F Buscar · Tab Panel"
        } else {
            "Ctrl+K Opciones · Tab Panel"
        };
        frame.render_widget(Paragraph::new(hint).style(DIM), keys);
    }
}

impl App {
    fn draw_record(&mut self, frame: &mut Frame, area: Rect) {
        let mut lines = Vec::new();
        if self.page == Page::Plugins
            && let Some(catalogue) = &self.catalogues[0]
        {
            for (field, label) in [
                ("catalogue_error", "Catálogo web"),
                ("mcp_catalogue_error", "Fuentes MCP"),
            ] {
                if let Some(error) = catalogue[field].as_str() {
                    lines.push(Line::styled(
                        format!("{label} · {}", safe(error)),
                        NORMAL.fg(ERROR),
                    ));
                    lines.push(Line::default());
                }
            }
        }
        if let Some(row) = self.selected_row() {
            lines.extend(record_lines(&row));
            if row.kind == RowKind::Assignment
                && let Some(record) = self.snapshot.assignments.iter().find(|a| a.id == row.id)
            {
                if let Some(date) = &record.next_execution_at {
                    lines.push(Line::styled(
                        format!("Próxima ejecución prevista   {}", safe(date)),
                        DIM,
                    ));
                }
                lines.push(Line::styled(format!("Revisión   {}", record.revision), DIM));
            }
        } else {
            let text = if self.page == Page::Assignments && !self.snapshot.assignments_enabled {
                "Encargos está desactivado."
            } else {
                "No hay contenido disponible"
            };
            lines.push(Line::styled(text, DIM));
        }
        scrolled(
            frame,
            area,
            Paragraph::new(lines)
                .style(NORMAL)
                .wrap(Wrap { trim: false }),
            &mut self.scroll,
        );
    }

    fn chat_lines(&self, width: u16) -> (Vec<Line<'static>>, Option<usize>) {
        let mut lines = Vec::new();
        let mut anchor = None;
        let mut date = None;
        for entry in &self.messages {
            let message = &entry.message;
            let day = message
                .created_at
                .split('T')
                .next()
                .filter(|d| !d.is_empty());
            if day != date {
                date = day;
                if let Some(day) = day {
                    lines.push(Line::styled(safe(day), DIM.bg(SURFACE)).centered());
                    lines.push(Line::default());
                }
            }
            if entry.starts_session && !lines.is_empty() {
                lines.push(Line::styled("Nueva conversación", DIM).centered());
                lines.push(Line::default());
            }
            let selected = self.message.as_ref() == Some(&entry.id);
            if selected {
                anchor = Some(lines.len());
            }
            let outgoing = message.speaker == "user";
            let alignment = if outgoing {
                Alignment::Right
            } else {
                Alignment::Left
            };
            if selected {
                let name = if outgoing {
                    "Tú"
                } else {
                    self.assistant_name()
                };
                lines.push(Line::styled(format!("› {}", safe(name)), BOLD).alignment(alignment));
            }
            let mut content = Vec::new();
            if message.speaker == "system" {
                content.push(Line::styled("Sistema", DIM));
            }
            if let Some(quote) = &entry.quote {
                for line in safe(&quote.text).lines() {
                    content.push(Line::styled(format!("│ {line}"), DIM));
                }
                if quote.source_message_id.is_none() {
                    content.push(Line::styled("Mensaje original no disponible", DIM));
                }
            }
            if outgoing {
                content.extend(
                    safe(&message.text)
                        .split('\n')
                        .map(|line| Line::raw(line.to_owned())),
                );
            } else {
                content.extend(markdown_lines(&message.text));
            }
            let flag = match message.interruption {
                Some(api::MessageInterruption::Cancelled) => Some("Respuesta detenida"),
                Some(api::MessageInterruption::Failed) => Some("Respuesta interrumpida"),
                None => None,
            };
            if let Some(flag) = flag {
                content.push(Line::styled(flag, DIM));
            }
            let bg = if outgoing { HONEY } else { SIDEBAR };
            lines.extend(bubble(content, width, bg, alignment));
            if !entry.tools.is_empty() {
                lines.push(Line::styled(
                    format!("  Usó herramientas · {}", entry.tools.len()),
                    NORMAL.fg(LINK),
                ));
            }
            lines.push(Line::default());
        }
        if !self.snapshot.reply.is_empty() {
            let mut reply = markdown_lines(&self.snapshot.reply);
            if let Some(interruption) = self.snapshot.reply_interruption {
                reply.push(Line::styled(
                    if interruption == api::MessageInterruption::Cancelled {
                        "Respuesta detenida"
                    } else {
                        "Respuesta interrumpida"
                    },
                    DIM,
                ));
            }
            lines.extend(bubble(reply, width, SIDEBAR, Alignment::Left));
        }
        if lines.is_empty() {
            lines.push(Line::styled("Escribe un mensaje para empezar.", DIM).centered());
        }
        (lines, anchor)
    }

    fn draw_modal(&mut self, frame: &mut Frame, area: Rect) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        self.targets.clear();
        let height = if matches!(modal, Modal::Confirm { .. }) {
            area.height.min(8)
        } else {
            area.height.saturating_sub(4).clamp(6, 23)
        };
        let rect = centered(
            Rect::new(
                area.x,
                area.y + (area.height - height) / 2,
                area.width,
                height,
            ),
            86,
        );
        frame.render_widget(Clear, rect);
        let title = match modal {
            Modal::Menu { title, .. } => title,
            Modal::Confirm { .. } => "Confirmar",
            Modal::Edit { title, .. } | Modal::Reader { title, .. } => title,
            Modal::Form(form) => form.title,
        };
        let outer = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(Line::styled(format!(" {} ", safe(title)), BOLD))
            .style(NORMAL.bg(SIDEBAR))
            .border_style(Style::new().fg(RULE));
        let inner = inset(outer.inner(rect), 1, 0);
        frame.render_widget(outer, rect);
        let [body, controls] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
        self.targets.push((body, Hit::ModalBody));
        let action = match modal {
            Modal::Menu { items, index, .. } => {
                let list =
                    List::new(items.iter().map(|(label, _)| {
                        ListItem::new(clipped(label, body.width.saturating_sub(2)))
                    }))
                    .highlight_symbol("› ")
                    .highlight_style(SELECTED);
                let mut state = ListState::default().with_selected(Some(*index));
                frame.render_stateful_widget(list, body, &mut state);
                for offset in
                    0..usize::from(body.height).min(items.len().saturating_sub(state.offset()))
                {
                    self.targets.push((
                        Rect::new(body.x, body.y + offset as u16, body.width, 1),
                        Hit::MenuItem(state.offset() + offset),
                    ));
                }
                None
            }
            Modal::Form(form) => {
                draw_settings_form(frame, body, form, &mut self.targets, &self.status);
                Some(("Ctrl+S Guardar", Hit::ModalSave))
            }
            Modal::Edit { input, .. } => {
                input.draw(frame, body, self.pending.is_none());
                Some(("Ctrl+S Guardar", Hit::ModalSave))
            }
            Modal::Confirm { text, .. } => {
                frame.render_widget(Paragraph::new(safe(text)).wrap(Wrap { trim: false }), body);
                Some(("Confirmar", Hit::ModalConfirm))
            }
            Modal::Reader { text, scroll, .. } => {
                scrolled(
                    frame,
                    body,
                    Paragraph::new(safe(text))
                        .style(NORMAL)
                        .wrap(Wrap { trim: false }),
                    scroll,
                );
                None
            }
        };
        let width = controls.width.min(15);
        self.button(
            frame,
            Rect::new(controls.x, controls.y, width, 1),
            "Esc Volver",
            DIM,
            Hit::ModalClose,
        );
        if let Some((label, hit)) = action
            && controls.width >= 2 * width
        {
            self.button(
                frame,
                Rect::new(controls.right() - width, controls.y, width, 1),
                label,
                ACTION,
                hit,
            );
        }
    }
}

fn draw_settings_form(
    frame: &mut Frame,
    body: Rect,
    form: &settings::Form,
    targets: &mut Vec<(Rect, Hit)>,
    status: &str,
) {
    let note = if !status.is_empty() {
        status
    } else if !form.note().is_empty() {
        form.note()
    } else if form.editing.is_some() {
        "Intro aplica el campo · Esc cancela la edición"
    } else {
        "Intro edita · ← → cambia una opción"
    };
    let note_height = if note.is_empty() || body.height < 3 {
        0
    } else {
        2
    };
    let [fields, note_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(note_height)]).areas(body);
    if note_height > 0 {
        frame.render_widget(
            Paragraph::new(safe(note))
                .style(DIM)
                .wrap(Wrap { trim: true }),
            note_area,
        );
    }
    let visible = form.visible();
    let offset = form
        .selected
        .saturating_sub(usize::from(fields.height).saturating_sub(1));
    for (index, &field) in visible
        .iter()
        .enumerate()
        .skip(offset)
        .take(fields.height.into())
    {
        let row = Rect::new(
            fields.x,
            fields.y + (index - offset) as u16,
            fields.width,
            1,
        );
        let active = index == form.selected;
        let [label, value] =
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(row);
        let caption = format!(
            "{} {}",
            if active { "›" } else { " " },
            form.fields[field].label
        );
        frame.render_widget(
            Paragraph::new(clipped(&caption, label.width)).style(if active {
                SELECTED
            } else {
                NORMAL
            }),
            label,
        );
        if active && let Some(input) = &form.editing {
            fill(frame, value, SURFACE);
            input.draw(frame, value, true);
        } else {
            frame.render_widget(
                Paragraph::new(clipped(&form.display(field), value.width)).style(if active {
                    ACTION
                } else {
                    DIM
                }),
                value,
            );
        }
        targets.push((row, Hit::FormField(index)));
    }
}

fn record_lines(row: &Row) -> Vec<Line<'static>> {
    type Labels = &'static [(&'static str, &'static str)];
    let (fields, sections): (Labels, Labels) = match row.kind {
        RowKind::Assignment => (
            &[
                ("status", "Estado"),
                ("kind", "Tipo"),
                ("priority", "Prioridad"),
                ("timezone", "Zona horaria"),
                ("notify_at", "Entrega"),
            ],
            &[
                ("description", "Objetivo"),
                ("context", "Contexto"),
                ("reason", "Motivo"),
            ],
        ),
        RowKind::Web => (
            &[
                ("manifest/id", "Identificador"),
                ("manifest/origin", "Sitio"),
                ("revision", "Revisión"),
            ],
            &[("manifest/description", "Descripción")],
        ),
        RowKind::Mcp => (
            &[
                ("id", "Identificador"),
                ("transport", "Transporte"),
                ("enabled", "Habilitado"),
                ("connection_status", "Conexión"),
                ("tool_count", "Herramientas"),
                ("allowed_count", "Autorizadas"),
            ],
            &[],
        ),
        RowKind::Job => (
            &[
                ("state", "Estado"),
                ("plugin_id", "Plugin"),
                ("origin", "Sitio"),
            ],
            &[("objective", "Objetivo")],
        ),
        RowKind::Architect => (
            &[
                ("role", "Rol"),
                ("provider", "Proveedor"),
                ("model", "Modelo"),
                ("effort", "Esfuerzo"),
                ("enabled", "Habilitado"),
            ],
            &[
                ("personality", "Personalidad"),
                ("instructions", "Instrucciones"),
            ],
        ),
        RowKind::Settings => match row.id.as_str() {
            "plugin_builder" => (
                &[("model", "Modelo"), ("effort", "Esfuerzo")],
                &[("detalle", "Detalle")],
            ),
            "telegram" => (
                &[
                    ("estado", "Conexión"),
                    ("bot", "Bot"),
                    ("usuarios", "Usuarios"),
                    ("pendientes", "Pendientes de aprobación"),
                    ("inciertas", "Entregas inciertas"),
                ],
                &[],
            ),
            "assistant" => (
                &[
                    ("model", "Modelo"),
                    ("effort", "Esfuerzo"),
                    ("read_files", "Leer archivos"),
                    ("write_files", "Editar archivos"),
                    ("run_commands", "Ejecutar comandos"),
                    ("local_actions", "Controlar aplicaciones"),
                ],
                &[],
            ),
            "voice" => (
                &[
                    ("enabled", "Habilitada"),
                    ("provider", "Proveedor"),
                    ("voice", "Voz Kokoro"),
                    ("inworld_voice", "Voz Inworld"),
                    ("speed_percent", "Velocidad (%)"),
                    ("unload_minutes", "Inactividad (min)"),
                ],
                &[],
            ),
            "dictation" => (
                &[
                    ("enabled", "Habilitado"),
                    ("shortcut", "Atajo"),
                    ("hold", "Mantener pulsado"),
                    ("microphone", "Micrófono"),
                    ("unload_minutes", "Inactividad (min)"),
                ],
                &[],
            ),
            _ => (
                &[
                    ("nombre", "Nombre"),
                    ("imagen", "Imagen personalizada"),
                    ("estado", "Estado"),
                    ("inactividad (min)", "Inactividad (min)"),
                ],
                &[("detalle", "Detalle")],
            ),
        },
        RowKind::Chat => (&[], &[]),
    };
    let mut lines = vec![Line::default()];
    if row.data.is_null() {
        lines.push(Line::styled("Desactivado", DIM));
        return lines;
    }
    for (key, label) in fields {
        let value = key.split('/').fold(&row.data, |value, part| &value[part]);
        let text = match value {
            Value::Bool(value) => if *value { "Sí" } else { "No" }.into(),
            Value::Number(value) => value.to_string(),
            Value::String(value) if !value.is_empty() => field_display(key, value).into(),
            _ => continue,
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{label}   "), DIM),
            Span::raw(safe(&text)),
        ]));
    }
    for (key, label) in sections {
        let value = key.split('/').fold(&row.data, |value, part| &value[part]);
        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
            lines.push(Line::default());
            lines.push(Line::styled(*label, BOLD));
            lines.extend(safe(text).lines().map(|line| Line::raw(line.to_owned())));
        }
    }
    lines
}

fn field_display<'a>(field: &str, value: &'a str) -> &'a str {
    match (field, value) {
        ("status", "active") => "Activo",
        ("status", "paused") => "Pausado",
        ("status", "completed") => "Completado",
        ("status", "cancelled") => "Cancelado",
        ("kind", "goal") => "Objetivo",
        ("kind", "one_time") => "Puntual",
        ("kind", "recurring") => "Recurrente",
        ("priority", "low") => "Baja",
        ("priority", "normal") => "Normal",
        ("priority", "high") => "Alta",
        ("priority", "critical") => "Crítica",
        ("connection_status", "connected") => "Conectado",
        ("connection_status", "disconnected") => "Desconectado",
        _ => value,
    }
}

fn plain_markdown(text: &str) -> String {
    markdown_lines(text)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn markdown_lines(text: &str) -> Vec<Line<'static>> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let text = safe(text);
    let mut lines = vec![Line::default()];
    let mut styles = vec![NORMAL];
    for event in Parser::new_ext(
        &text,
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES,
    ) {
        let style = *styles.last().expect("estilo base");
        let content = match event {
            Event::Start(tag) => {
                let next = match tag {
                    Tag::Strong | Tag::Heading { .. } => style.add_modifier(Modifier::BOLD),
                    Tag::Emphasis => style.add_modifier(Modifier::ITALIC),
                    Tag::Strikethrough => style.add_modifier(Modifier::CROSSED_OUT),
                    Tag::Link { .. } => style.fg(LINK).add_modifier(Modifier::UNDERLINED),
                    Tag::CodeBlock(_) => style.fg(ACCENT),
                    _ => style,
                };
                styles.push(next);
                match tag {
                    Tag::Item => Some(("• ".into(), next)),
                    Tag::BlockQuote(_) => Some(("│ ".into(), DIM)),
                    _ => None,
                }
            }
            Event::End(tag) => {
                styles.pop();
                match tag {
                    TagEnd::Paragraph
                    | TagEnd::Heading(_)
                    | TagEnd::CodeBlock
                    | TagEnd::Item
                    | TagEnd::TableRow
                    | TagEnd::TableHead => lines.push(Line::default()),
                    TagEnd::TableCell => lines
                        .last_mut()
                        .expect("línea base")
                        .spans
                        .push(Span::styled("  │  ", DIM)),
                    _ => {}
                }
                None
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                Some((text.into_string(), style))
            }
            Event::Code(text) => Some((text.into_string(), style.fg(ACCENT))),
            Event::SoftBreak => Some((" ".into(), style)),
            Event::HardBreak => {
                lines.push(Line::default());
                None
            }
            Event::Rule => Some(("──────".into(), DIM)),
            _ => None,
        };
        if let Some((content, style)) = content {
            for (index, part) in content.split('\n').enumerate() {
                if index > 0 {
                    lines.push(Line::default());
                }
                lines
                    .last_mut()
                    .expect("línea base")
                    .spans
                    .push(Span::styled(part.to_owned(), style));
            }
        }
    }
    while lines.last().is_some_and(|line| line.width() == 0) {
        lines.pop();
    }
    lines
}

fn bubble(
    content: Vec<Line<'static>>,
    width: u16,
    bg: Color,
    alignment: Alignment,
) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let limit = (width * 3 / 4)
        .clamp(10, 76)
        .min(width.saturating_sub(2))
        .max(1);
    let mut wrapped = Vec::new();
    for line in content {
        let mut spans = Vec::new();
        let mut used = 0;
        for span in line.spans {
            for word in span.content.split_word_bounds() {
                let cells = word.width();
                if used > 0 && used + cells > limit && !word.trim().is_empty() {
                    wrapped.push((std::mem::take(&mut spans), used));
                    used = 0;
                }
                if word.trim().is_empty() && (used == 0 || used + cells > limit) {
                    continue;
                }
                if cells <= limit {
                    spans.push(Span::styled(word.to_owned(), span.style));
                    used += cells;
                } else {
                    let mut part = String::new();
                    for grapheme in word.graphemes(true) {
                        let cells = grapheme.width();
                        if used > 0 && used + cells > limit {
                            spans.push(Span::styled(std::mem::take(&mut part), span.style));
                            wrapped.push((std::mem::take(&mut spans), used));
                            used = 0;
                        }
                        part.push_str(grapheme);
                        used += cells;
                    }
                    if !part.is_empty() {
                        spans.push(Span::styled(part, span.style));
                    }
                }
            }
        }
        wrapped.push((spans, used));
    }
    let bubble_width = wrapped.iter().map(|(_, used)| *used).max().unwrap_or(0);
    wrapped
        .into_iter()
        .map(|(mut spans, used)| {
            spans.insert(0, Span::raw(" "));
            spans.push(Span::raw(" ".repeat(1 + bubble_width - used)));
            Line::from(spans).style(NORMAL.bg(bg)).alignment(alignment)
        })
        .collect()
}
