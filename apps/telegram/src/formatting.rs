//! Markdown no confiable → texto y entidades tipadas; nunca se activa parse_mode.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Bold,
    Italic,
    Strikethrough,
    Code,
    Pre,
    TextLink,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Entity {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub offset: usize,
    pub length: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Message {
    pub text: String,
    pub entities: Vec<Entity>,
}
struct Open {
    end: TagEnd,
    kind: Kind,
    offset: usize,
    url: Option<String>,
}
#[derive(Default)]
struct Renderer {
    message: Message,
    units: usize,
    open: Vec<Open>,
    lists: Vec<Option<u64>>,
}
impl Renderer {
    fn push(&mut self, text: &str) {
        self.message.text.push_str(text);
        self.units += text.encode_utf16().count();
    }
    fn newline(&mut self, count: usize) {
        if self.message.text.is_empty() {
            return;
        }
        let present = self
            .message
            .text
            .chars()
            .rev()
            .take_while(|c| *c == '\n')
            .count();
        for _ in present..count {
            self.push("\n");
        }
    }
    fn start(&mut self, end: TagEnd, kind: Kind, url: Option<String>) {
        self.open.push(Open {
            end,
            kind,
            offset: self.units,
            url,
        });
    }
    fn close(&mut self, end: TagEnd) {
        if let Some(index) = self.open.iter().rposition(|open| open.end == end) {
            let open = self.open.remove(index);
            if self.units > open.offset {
                self.message.entities.push(Entity {
                    kind: open.kind,
                    offset: open.offset,
                    length: self.units - open.offset,
                    url: open.url,
                });
            }
        }
    }
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Strong => self.start(TagEnd::Strong, Kind::Bold, None),
                Tag::Emphasis => self.start(TagEnd::Emphasis, Kind::Italic, None),
                Tag::Strikethrough => self.start(TagEnd::Strikethrough, Kind::Strikethrough, None),
                Tag::Heading { level, .. } => {
                    self.newline(2);
                    self.start(TagEnd::Heading(level), Kind::Bold, None);
                }
                Tag::CodeBlock(_) => {
                    self.newline(2);
                    self.start(TagEnd::CodeBlock, Kind::Pre, None);
                }
                Tag::Link { dest_url, .. } if safe_url(&dest_url) => {
                    self.start(TagEnd::Link, Kind::TextLink, Some(dest_url.into_string()));
                }
                Tag::List(first) => {
                    self.newline(1);
                    self.lists.push(first);
                }
                Tag::Item => {
                    self.newline(1);
                    let indent = "  ".repeat(self.lists.len().saturating_sub(1));
                    self.push(&indent);
                    let marker = match self.lists.last_mut() {
                        Some(Some(number)) => {
                            let marker = format!("{number}. ");
                            *number = number.saturating_add(1);
                            marker
                        }
                        _ => "• ".into(),
                    };
                    self.push(&marker);
                }
                Tag::BlockQuote(_) => {
                    self.newline(2);
                    self.push("› ");
                }
                _ => {}
            },
            Event::End(end) => {
                self.close(end);
                match end {
                    TagEnd::Paragraph => self.newline(if self.lists.is_empty() { 2 } else { 1 }),
                    TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::BlockQuote(_) => {
                        self.newline(2)
                    }
                    TagEnd::List(_) => {
                        self.lists.pop();
                        self.newline(if self.lists.is_empty() { 2 } else { 1 });
                    }
                    TagEnd::Item | TagEnd::TableRow | TagEnd::TableHead => self.newline(1),
                    TagEnd::TableCell => self.push(" | "),
                    _ => {}
                }
            }
            Event::Code(text) => {
                self.start(TagEnd::CodeBlock, Kind::Code, None);
                self.push(&text);
                self.close(TagEnd::CodeBlock);
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => self.push(&text),
            Event::SoftBreak | Event::HardBreak => self.push("\n"),
            Event::Rule => {
                self.newline(2);
                self.push("────");
                self.newline(2);
            }
            Event::TaskListMarker(checked) => self.push(if checked { "☑ " } else { "☐ " }),
            _ => {}
        }
    }
}
fn safe_url(value: &str) -> bool {
    if value.chars().any(char::is_control) {
        return false;
    }
    reqwest::Url::parse(value).is_ok_and(|url| match url.scheme() {
        "https" | "http" => {
            url.host_str().is_some() && url.username().is_empty() && url.password().is_none()
        }
        "mailto" => !url.path().is_empty(),
        _ => false,
    })
}
impl Message {
    pub fn render(source: &str) -> Self {
        // Wikilinks, HTML y extensiones que crean acciones quedan fuera del contrato.
        let options =
            Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
        let mut renderer = Renderer::default();
        for event in Parser::new_ext(source, options) {
            renderer.event(event);
        }
        let mut message = renderer.message;
        message
            .text
            .truncate(message.text.trim_end_matches('\n').len());
        // Telegram prohíbe que code/pre se solapen con cualquier otro estilo.
        let code: Vec<_> = message
            .entities
            .iter()
            .filter(|e| matches!(e.kind, Kind::Code | Kind::Pre))
            .map(|e| (e.offset, e.offset + e.length))
            .collect();
        let mut entities = Vec::new();
        for entity in message.entities {
            if matches!(entity.kind, Kind::Code | Kind::Pre) {
                entities.push(entity);
                continue;
            }
            let mut spans = vec![(entity.offset, entity.offset + entity.length)];
            for &(start, end) in &code {
                spans = spans
                    .into_iter()
                    .flat_map(|(a, b)| [(a, b.min(start)), (a.max(end), b)])
                    .filter(|(a, b)| a < b)
                    .collect();
            }
            entities.extend(spans.into_iter().map(|(a, b)| Entity {
                offset: a,
                length: b - a,
                ..entity.clone()
            }));
        }
        message.entities = entities;
        if message.text.trim().is_empty() {
            // Una respuesta formada solo por sintaxis nunca genera un envío vacío.
            return Self {
                text: source.into(),
                entities: vec![],
            };
        }
        message
    }
    /// Se corta el texto ya interpretado y se recalculan los rangos en cada parte.
    pub fn parts(&self, limit: usize) -> Vec<Self> {
        assert!(limit >= 2);
        let mut boundaries = vec![(0, 0)];
        let (mut units, mut part_units) = (0, 0);
        for (byte, c) in self.text.char_indices() {
            if part_units + c.len_utf16() > limit {
                boundaries.push((byte, units));
                part_units = 0;
            }
            units += c.len_utf16();
            part_units += c.len_utf16();
        }
        boundaries.push((self.text.len(), units));
        boundaries
            .windows(2)
            .filter(|pair| pair[0].0 < pair[1].0)
            .map(|pair| {
                let ((a, start), (b, end)) = (pair[0], pair[1]);
                let mut entities: Vec<_> = self
                    .entities
                    .iter()
                    .filter_map(|entity| {
                        let left = start.max(entity.offset);
                        let right = end.min(entity.offset + entity.length);
                        (left < right).then(|| Entity {
                            offset: left - start,
                            length: right - left,
                            ..entity.clone()
                        })
                    })
                    .collect();
                entities.sort_by_key(|entity| (entity.offset, std::cmp::Reverse(entity.length)));
                // El exceso de estilos se degrada a texto, sin perder contenido ni rechazar el envío.
                entities.truncate(100);
                Self {
                    text: self.text[a..b].into(),
                    entities,
                }
            })
            .collect()
    }
    pub fn bounded(&self) -> Self {
        self.parts(4096).into_iter().next().unwrap_or_else(|| Self {
            text: "Respuesta vacía".into(),
            entities: vec![],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn styled(message: &Message, kind: Kind) -> Vec<String> {
        let units: Vec<_> = message.text.encode_utf16().collect();
        message
            .entities
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| String::from_utf16(&units[e.offset..e.offset + e.length]).unwrap())
            .collect()
    }
    #[test]
    fn screenshot_bold_is_rendered_without_literal_markers() {
        let message = Message::render(
            "Así quedó:\n\n- **Tú, el jueves:** «Hola».\n- **Ana:** «¿Y esto?»\n- **Tú, el lunes:** **«Hola»**.\n\nPor ahora no hay respuesta.",
        );
        assert_eq!(
            message.text,
            "Así quedó:\n\n• Tú, el jueves: «Hola».\n• Ana: «¿Y esto?»\n• Tú, el lunes: «Hola».\n\nPor ahora no hay respuesta."
        );
        assert_eq!(
            styled(&message, Kind::Bold),
            ["Tú, el jueves:", "Ana:", "Tú, el lunes:", "«Hola»"]
        );
    }
    #[test]
    fn utf16_styles_and_nested_code_are_valid() {
        let message = Message::render("🙂 **Sí *tú* `a ** b` fin** ~~no~~").bounded();
        assert_eq!(message.text, "🙂 Sí tú a ** b fin no");
        assert_eq!(styled(&message, Kind::Bold), ["Sí tú ", " fin"]);
        assert_eq!(styled(&message, Kind::Italic), ["tú"]);
        assert_eq!(styled(&message, Kind::Code), ["a ** b"]);
        assert_eq!(styled(&message, Kind::Strikethrough), ["no"]);
        assert_eq!(message.entities[0].offset, 3);
    }
    #[test]
    fn html_is_literal_and_only_safe_link_schemes_create_entities() {
        let message = Message::render("<b>literal</b> & <script>x</script> [web](https://example.org/?a=1&b=2) [mail](mailto:a@example.org) [bad](javascript:alert) [file](file:///tmp/x) [tg](tg://user?id=1) [login](https://user:pass@example.org)").bounded();
        assert!(
            message
                .text
                .starts_with("<b>literal</b> & <script>x</script> web")
        );
        assert_eq!(styled(&message, Kind::TextLink), ["web", "mail"]);
        assert_eq!(message.entities.len(), 2);
        for bad in [
            "data:text/html,hello",
            "javascript:alert(1)",
            "https://example.org/\npath",
            "//example.org",
            "https://user@example.org",
        ] {
            assert!(!safe_url(bad));
        }
    }
    #[test]
    fn code_and_escaped_asterisks_preserve_literal_content() {
        let message =
            Message::render("\\*literal\\*\n\n```rust\n**texto** <tag> & 🙂\n```\n\nfin").bounded();
        assert_eq!(message.text, "*literal*\n\n**texto** <tag> & 🙂\n\nfin");
        assert_eq!(styled(&message, Kind::Pre), ["**texto** <tag> & 🙂\n"]);
        assert!(styled(&message, Kind::Bold).is_empty());
    }
    #[test]
    fn long_formatted_text_splits_after_parsing_and_preserves_every_scalar() {
        let text = "🙂é".repeat(3000);
        let message = Message::render(&format!("**{text}**"));
        let parts = message.parts(4000);
        assert_eq!(parts.len(), 3);
        assert_eq!(
            parts.iter().map(|m| m.text.as_str()).collect::<String>(),
            text
        );
        for part in parts {
            assert!(part.text.encode_utf16().count() <= 4000);
            assert_eq!(styled(&part, Kind::Bold), [part.text.as_str()]);
            assert_eq!(part.entities[0].offset, 0);
        }
    }
    #[test]
    fn malformed_markdown_and_many_styles_remain_deliverable() {
        assert_eq!(
            Message::render("Dos * sueltos y **sin cerrar").text,
            "Dos * sueltos y **sin cerrar"
        );
        let source = "**a** ".repeat(150);
        let message = Message::render(&source).bounded();
        assert_eq!(message.entities.len(), 100);
        assert_eq!(message.text, "a ".repeat(150).trim_end());
        assert!(!Message::render("[empty]()").bounded().text.is_empty());
    }
    #[test]
    fn headings_lists_quotes_tables_and_images_have_readable_text() {
        let message = Message::render("# Título\n\n1. uno\n2. dos\n\n> cita\n\n![imagen](https://example.org/a.png)\n\n| A | B |\n| - | - |\n| x | y |").bounded();
        assert!(
            message
                .text
                .starts_with("Título\n\n1. uno\n2. dos\n\n› cita")
        );
        assert_eq!(styled(&message, Kind::Bold), ["Título"]);
        assert!(message.text.contains("imagen"));
        assert!(message.text.contains("x | y"));
        assert!(!message.text.contains("example.org"));
    }
}
