mod actions;
mod editor;
mod settings;
mod view;

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use crossterm::{
    event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture},
    execute,
};
use editor::Editor;
use gennie_backend::api::{self, ChatCursor, ChatEntry, ChatPage, Snapshot};
use serde_json::Value;
use std::{
    io::{self, IsTerminal},
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
type Task = Box<dyn FnOnce() -> Result<Output> + Send>;
type Save = Arc<dyn Fn(String) -> Result<Output> + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Chat,
    Assignments,
    Plugins,
    Employees,
    Settings,
}
impl Page {
    const ALL: [Self; 5] = [
        Self::Chat,
        Self::Assignments,
        Self::Plugins,
        Self::Employees,
        Self::Settings,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chats",
            Self::Assignments => "Encargos",
            Self::Plugins => "Plugins",
            Self::Employees => "Empleados",
            Self::Settings => "Ajustes",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    List,
    Detail,
    Input,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Chat,
    Assignment,
    Web,
    Job,
    Mcp,
    Employee,
    Settings,
}
#[derive(Clone)]
struct Row {
    kind: RowKind,
    id: String,
    label: String,
    data: Value,
}

enum Output {
    Done,
    Sent(u32, String),
    History(ChatPage, HistoryRequest),
    Catalogue(Page, Value),
    Reader(String, String),
    Refresh(Page),
    Open(Box<Action>),
}
enum HistoryRequest {
    Latest,
    Older,
    Find(String),
}
enum Action {
    Menu(&'static str, Menu),
    Form(settings::Form),
    Run(Task),
    Edit {
        title: String,
        initial: String,
        multiline: bool,
        save: Save,
    },
    Confirm(String, Task),
    Local(Local),
}
enum Local {
    Navigate(Page),
    Sessions,
    Help,
    Reply(String, String),
    ClearReply,
    Find(String),
    Quit,
    Discard,
}
type Menu = Vec<(String, Action)>;
enum Modal {
    Form(settings::Form),
    Menu {
        title: &'static str,
        items: Menu,
        index: usize,
    },
    Edit {
        title: String,
        original: String,
        input: Editor,
        multiline: bool,
        save: Save,
    },
    Confirm {
        text: String,
        action: Action,
        previous: Option<Box<Modal>>,
    },
    Reader {
        title: String,
        text: String,
        scroll: u16,
    },
}

struct Pending {
    thread: JoinHandle<()>,
    result: mpsc::Receiver<Result<Output>>,
}

struct App {
    snapshot: Arc<Snapshot>,
    page: Page,
    focus: Focus,
    selected: usize,
    filter: Editor,
    filtering: bool,
    sessions_visible: bool,
    draft: Editor,
    quote: Option<(String, String)>,
    sent: Option<(u32, String)>,
    submitting: bool,
    messages: Vec<ChatEntry>,
    before: Option<ChatCursor>,
    history_revision: Option<String>,
    message: Option<String>,
    scroll: u16,
    catalogues: [Option<Value>; 2],
    modal: Option<Modal>,
    pending: Option<Pending>,
    status: String,
    quit: bool,
    quit_requested: bool,
    redraw: bool,
    detail_height: u16,
    targets: Vec<(ratatui::layout::Rect, view::Hit)>,
    hover: Option<view::Hit>,
    anchor_message: bool,
    follow_chat: bool,
}

impl App {
    fn new(snapshot: Arc<Snapshot>) -> Self {
        Self {
            snapshot,
            page: Page::Chat,
            focus: Focus::Input,
            selected: 0,
            filter: Editor::default(),
            filtering: false,
            sessions_visible: false,
            draft: Editor::default(),
            quote: None,
            sent: None,
            submitting: false,
            messages: Vec::new(),
            before: None,
            history_revision: None,
            message: None,
            scroll: u16::MAX,
            catalogues: [None, None],
            modal: None,
            pending: None,
            status: String::new(),
            quit: false,
            quit_requested: false,
            redraw: true,
            detail_height: 1,
            targets: Vec::new(),
            hover: None,
            anchor_message: false,
            follow_chat: true,
        }
    }

    fn start(&mut self, task: Task) {
        if self.pending.is_some() {
            return;
        }
        let (send, result) = mpsc::channel();
        match thread::Builder::new()
            .name("gennie-tui-action".into())
            .spawn(move || {
                let _ = send.send(task());
            }) {
            Ok(thread) => {
                self.pending = Some(Pending { thread, result });
                self.status = "En curso…".into();
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn update(&mut self) -> Result<()> {
        let snapshot = api::snapshot()?;
        if !Arc::ptr_eq(&self.snapshot, &snapshot) {
            self.messages.retain(|entry| {
                snapshot
                    .conversations
                    .iter()
                    .any(|row| row.id == entry.conversation_id)
            });
            self.snapshot = snapshot;
            self.redraw = true;
        }
        self.acknowledge_draft();
        if let Some(pending) = &self.pending {
            let result = match pending.result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err("La operación terminó inesperadamente".into())
                }
            };
            if let Some(done) = self.pending.take() {
                let _ = done.thread.join();
            }
            self.redraw = true;
            self.submitting = false;
            self.status.clear();
            match result {
                Ok(output) => {
                    self.modal = None;
                    match output {
                        Output::Done => {}
                        Output::Sent(previous, text) => self.sent = Some((previous, text)),
                        Output::Catalogue(page, result) => {
                            if let Some(index) = catalogue_index(page) {
                                self.catalogues[index] = Some(result);
                            }
                        }
                        Output::Reader(title, text) => self.reader(title, text),
                        Output::Refresh(page) => self.load_catalogue(page),
                        Output::Open(action) => self.apply(*action),
                        Output::History(page, request) => self.install_history(page, request),
                    }
                }
                Err(error) => self.status = error,
            }
        }
        if self.quit_requested {
            self.quit_requested = false;
            self.request_quit();
            return Ok(());
        }
        if self.page == Page::Chat
            && self.pending.is_none()
            && self.modal.is_none()
            && self.history_revision.as_ref() != Some(&self.snapshot.history_revision)
        {
            let revision = self.snapshot.history_revision.clone();
            self.history_revision = Some(revision);
            self.start(Box::new(move || {
                api::load_chat_page(None).map(|page| Output::History(page, HistoryRequest::Latest))
            }));
        }
        Ok(())
    }

    fn acknowledge_draft(&mut self) {
        if let Some((previous, text)) = &self.sent {
            if self.snapshot.acknowledgement != *previous
                && self.snapshot.acknowledged_text.as_ref() == Some(text)
            {
                self.draft = Editor::default();
                self.quote = None;
                self.sent = None;
                self.message = None;
                self.scroll = u16::MAX;
                self.follow_chat = true;
                self.redraw = true;
            } else if !self.snapshot.busy && self.pending.is_none() {
                self.sent = None;
            }
        }
    }

    fn install_history(&mut self, mut page: ChatPage, request: HistoryRequest) {
        match request {
            HistoryRequest::Latest => {
                let old = self.messages.len();
                merge_history(&mut self.messages, page.messages);
                if old == 0 || self.before.is_none() {
                    self.before = page.before;
                }
            }
            HistoryRequest::Older => {
                let anchor = page.messages.last().map(|entry| entry.id.clone());
                merge_history(&mut self.messages, page.messages);
                self.before = page.before.take();
                self.message = anchor;
                self.anchor_message = true;
                self.follow_chat = false;
                self.focus = Focus::Detail;
            }
            HistoryRequest::Find(id) => {
                merge_history(&mut self.messages, page.messages);
                self.before = page.before;
                if self.messages.iter().any(|e| e.id == id) {
                    self.message = Some(id);
                    self.anchor_message = true;
                    self.follow_chat = false;
                    self.focus = Focus::Detail;
                } else {
                    self.status = "Mensaje original no disponible".into();
                }
            }
        }
    }

    fn load_catalogue(&mut self, page: Page) {
        if catalogue_index(page).is_some() {
            self.start(Box::new(move || {
                actions::catalogue(page).map(|v| Output::Catalogue(page, v))
            }));
        }
    }

    fn open_page(&mut self, page: Page) {
        if self.pending.is_some() || self.modal.is_some() {
            return;
        }
        self.page = page;
        self.selected = 0;
        self.filter = Editor::default();
        self.filtering = false;
        self.focus = if page == Page::Chat {
            Focus::Input
        } else {
            Focus::List
        };
        self.scroll = if page == Page::Chat { u16::MAX } else { 0 };
        self.follow_chat = page == Page::Chat;
        self.status.clear();
        self.load_catalogue(page);
    }

    fn reader(&mut self, title: String, text: String) {
        self.modal = Some(Modal::Reader {
            title,
            text,
            scroll: 0,
        });
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Form(form) => self.modal = Some(Modal::Form(form)),
            Action::Menu(title, items) => {
                self.modal = Some(Modal::Menu {
                    title,
                    items,
                    index: 0,
                })
            }
            Action::Run(task) => self.start(task),
            Action::Confirm(text, task) => {
                self.modal = Some(Modal::Confirm {
                    text,
                    action: Action::Run(task),
                    previous: None,
                });
            }
            Action::Edit {
                title,
                initial,
                multiline,
                save,
            } => {
                self.modal = Some(Modal::Edit {
                    title,
                    input: Editor::new(initial.clone()),
                    original: initial,
                    multiline,
                    save,
                });
            }
            Action::Local(Local::Navigate(page)) => self.open_page(page),
            Action::Local(Local::Sessions) => {
                self.focus = Focus::List;
                self.sessions_visible = true;
            }
            Action::Local(Local::Help) => self.reader("Ayuda".into(), view::HELP.into()),
            Action::Local(Local::Reply(id, text)) => {
                self.quote = Some((id, text));
                self.focus = Focus::Input;
            }
            Action::Local(Local::ClearReply) => self.quote = None,
            Action::Local(Local::Find(id)) => self.find(id),
            Action::Local(Local::Quit) => self.quit = true,
            Action::Local(Local::Discard) => self.modal = None,
        }
    }

    fn find(&mut self, id: String) {
        if self.messages.iter().any(|entry| entry.id == id) {
            self.message = Some(id);
            self.anchor_message = true;
            self.follow_chat = false;
            self.focus = Focus::Detail;
        } else if let Some(before) = self.before.clone() {
            self.start(Box::new(move || {
                let mut all = Vec::new();
                let mut cursor = Some(before);
                while let Some(before) = cursor {
                    let page = api::load_chat_page(Some(before))?;
                    let found = page.messages.iter().any(|entry| entry.id == id);
                    all.extend(page.messages);
                    cursor = page.before;
                    if found {
                        break;
                    }
                }
                Ok(Output::History(
                    ChatPage {
                        messages: all,
                        before: cursor,
                    },
                    HistoryRequest::Find(id),
                ))
            }));
        } else {
            self.status = "Mensaje original no disponible".into();
        }
    }

    fn send(&mut self) {
        if self.draft.text.trim().is_empty() {
            return;
        }
        if self.pending.is_some() || self.sent.is_some() {
            self.status = "Espera a que Gennie confirme la operación actual.".into();
            return;
        }
        if self.snapshot.busy || self.snapshot.live_active {
            self.status = "Termina la respuesta o la sesión de voz antes de enviar.".into();
            return;
        }
        let text = self.draft.text.trim().to_owned();
        let quote = self.quote.as_ref().map(|(id, _)| id.clone());
        let previous = self.snapshot.acknowledgement;
        self.start(Box::new(move || {
            match quote {
                Some(id) => api::reply_to_message(text.clone(), id),
                None => api::send_message(text.clone()),
            }?;
            Ok(Output::Sent(previous, text))
        }));
        self.submitting = self.pending.is_some();
    }

    fn can_edit_draft(&self) -> bool {
        !self.submitting && self.sent.is_none() && !self.snapshot.live_active
    }

    fn composer_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Enter
            && !key
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT)
        {
            self.send();
        } else if self.can_edit_draft() {
            if ctrl(key, 'j') {
                self.draft.paste("\n", true);
            } else {
                self.draft.key(key, true);
            }
        }
    }

    fn stop_response(&mut self) {
        if let Some(turn) = self.snapshot.turn.as_ref().filter(|turn| !turn.stopping) {
            let id = turn.id.clone();
            self.start(Box::new(move || {
                api::stop_response(id).map(|()| Output::Done)
            }));
        }
    }

    fn composer_action(&mut self) {
        if self.snapshot.live_active {
            self.start(Box::new(|| api::set_live(false).map(|_| Output::Done)));
        } else if self.snapshot.turn.is_some() {
            self.stop_response();
        } else {
            self.send();
        }
    }

    fn new_chat(&mut self) {
        self.focus = Focus::Input;
        self.follow_chat = true;
        self.message = None;
        self.start(Box::new(|| api::new_chat().map(|_| Output::Done)));
    }

    fn open_menu(&mut self, navigation: bool) {
        let (title, mut items) = if navigation {
            let items = Page::ALL
                .map(|page| (page.label().into(), Action::Local(Local::Navigate(page))))
                .into_iter()
                .collect::<Menu>();
            ("Navegación y opciones", items)
        } else {
            ("Opciones", Vec::new())
        };
        items.extend(self.actions());
        items.push(("Ayuda de teclado".into(), Action::Local(Local::Help)));
        self.modal = Some(Modal::Menu {
            title,
            items,
            index: 0,
        });
    }

    fn search(&mut self) {
        self.focus = Focus::List;
        self.filtering = true;
        if self.page == Page::Chat {
            self.sessions_visible = true;
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        use view::Hit;
        let position = ratatui::layout::Position::new(event.column, event.row);
        let target = self
            .targets
            .iter()
            .rev()
            .find(|(area, _)| area.contains(position))
            .map(|(_, hit)| *hit);
        if event.kind == MouseEventKind::Moved {
            self.hover = target;
            return;
        }
        match (event.kind, target) {
            (MouseEventKind::Down(MouseButton::Left), Some(hit)) if self.pending.is_none() => {
                match hit {
                    Hit::Page(page) => self.open_page(page),
                    Hit::Menu => self.open_menu(false),
                    Hit::EditSettings => self.edit_selected_settings(),
                    Hit::FormField(index) => {
                        if let Some(Modal::Form(form)) = &mut self.modal {
                            if let Err(error) = form.finish_field() {
                                self.status = error;
                                return;
                            }
                            form.selected = index;
                        }
                        self.modal_key(KeyEvent::from(KeyCode::Enter));
                    }
                    Hit::Model(id) => {
                        self.open_page(Page::Settings);
                        if let Some(index) = self.rows().iter().position(|row| row.id == id) {
                            self.selected = index;
                        }
                    }
                    Hit::NewChat => self.new_chat(),
                    Hit::Browser => {
                        self.start(Box::new(|| api::open_browser().map(|_| Output::Done)))
                    }
                    Hit::Search => self.search(),
                    Hit::Sessions => {
                        self.focus = Focus::List;
                        self.filtering = false;
                        self.sessions_visible = !self.sessions_visible;
                    }
                    Hit::Focus(focus) => {
                        self.focus = focus;
                        self.filtering = false;
                    }
                    Hit::Composer => {
                        self.focus = Focus::Input;
                        self.filtering = false;
                        self.composer_action();
                    }
                    Hit::Older => self.older(),
                    Hit::Row(index) => {
                        self.selected = index;
                        self.filtering = false;
                        self.list_key(KeyEvent::from(KeyCode::Enter));
                    }
                    Hit::MenuItem(index) => {
                        if let Some(Modal::Menu { index: current, .. }) = &mut self.modal {
                            *current = index;
                        }
                        self.modal_key(KeyEvent::from(KeyCode::Enter));
                    }
                    Hit::ModalClose => self.modal_key(KeyEvent::from(KeyCode::Esc)),
                    Hit::ModalConfirm => self.modal_key(KeyEvent::from(KeyCode::Enter)),
                    Hit::ModalSave => {
                        self.modal_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
                    }
                    Hit::ModalBody => {}
                }
            }
            (MouseEventKind::ScrollUp | MouseEventKind::ScrollDown, Some(hit)) => {
                let code = if event.kind == MouseEventKind::ScrollUp {
                    KeyCode::Up
                } else {
                    KeyCode::Down
                };
                let key = KeyEvent::from(code);
                for _ in 0..3 {
                    if self.modal.is_some() {
                        self.modal_key(key);
                    } else if matches!(hit, Hit::Row(_) | Hit::Focus(Focus::List)) {
                        self.focus = Focus::List;
                        self.list_key(key);
                    } else if hit == Hit::Focus(Focus::Detail) {
                        self.detail_key(key);
                    }
                }
            }
            _ => {}
        }
    }

    fn older(&mut self) {
        if let Some(before) = self.before.clone() {
            self.start(Box::new(move || {
                api::load_chat_page(Some(before))
                    .map(|page| Output::History(page, HistoryRequest::Older))
            }));
        } else {
            self.status = "Inicio del historial".into();
        }
    }

    fn event(&mut self, event: Event) {
        self.redraw = true;
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
            Event::Mouse(event) => self.mouse(event),
            Event::Paste(value) => {
                if self.modal.is_none() && self.focus == Focus::Input && self.can_edit_draft() {
                    self.draft.paste(&value, true);
                } else if self.pending.is_none() {
                    if let Some(Modal::Form(form)) = &mut self.modal {
                        if let Some(input) = &mut form.editing {
                            input.paste(&value, false);
                        }
                    } else if let Some(Modal::Edit {
                        input, multiline, ..
                    }) = &mut self.modal
                    {
                        input.paste(&value, *multiline);
                    } else if self.modal.is_none() && self.filtering {
                        self.filter.paste(&value, false);
                        self.selected = 0;
                    }
                }
            }
            _ => {}
        }
    }

    fn request_quit(&mut self) {
        if self.pending.is_some() {
            self.quit_requested = true;
            self.status = "Saliendo cuando termine la operación…".into();
            return;
        }
        let edited = matches!(
            &self.modal,
            Some(Modal::Edit { input, original, .. }) if &input.text != original
        );
        let form_changed = matches!(&self.modal, Some(Modal::Form(form)) if form.dirty());
        if edited || form_changed || !self.draft.text.is_empty() {
            let previous = self.modal.take().map(Box::new);
            self.modal = Some(Modal::Confirm {
                text: "Salir y descartar los borradores".into(),
                action: Action::Local(Local::Quit),
                previous,
            });
        } else {
            self.quit = true;
        }
    }

    fn key(&mut self, key: KeyEvent) {
        if ctrl(key, 'q') || ctrl(key, 'c') {
            self.request_quit();
            return;
        }
        if self.pending.is_some() {
            if self.modal.is_none() && self.focus == Focus::Input {
                self.composer_key(key);
            }
            return;
        }
        if self.modal.is_some() {
            self.modal_key(key);
            return;
        }
        if ctrl(key, 'k') {
            self.open_menu(true);
            return;
        }
        if ctrl(key, 'f') {
            self.search();
            return;
        }
        if self.page == Page::Chat && ctrl(key, 'n') {
            self.new_chat();
            return;
        }
        if self.page == Page::Chat && ctrl(key, 'x') {
            self.stop_response();
            return;
        }
        match key.code {
            _ if self.filtering => match key.code {
                KeyCode::Esc => {
                    self.filter = Editor::default();
                    self.filtering = false;
                }
                KeyCode::Enter => self.filtering = false,
                _ => {
                    self.filter.key(key, false);
                    self.selected = 0;
                }
            },
            KeyCode::Tab | KeyCode::BackTab => {
                let order: &[Focus] = if self.page == Page::Chat {
                    &[Focus::List, Focus::Detail, Focus::Input]
                } else {
                    &[Focus::List, Focus::Detail]
                };
                let pos = order.iter().position(|f| *f == self.focus).unwrap_or(0);
                let step = if key.code == KeyCode::BackTab
                    || key.modifiers.contains(KeyModifiers::SHIFT)
                {
                    order.len() - 1
                } else {
                    1
                };
                self.focus = order[(pos + step) % order.len()];
            }
            KeyCode::Esc if self.page == Page::Chat && self.focus != Focus::Input => {
                self.focus = Focus::Input;
            }
            _ if ctrl(key, 'g') && self.page == Page::Chat => self.send(),
            _ => match self.focus {
                Focus::Input => self.composer_key(key),
                Focus::List => self.list_key(key),
                Focus::Detail => self.detail_key(key),
            },
        }
    }

    fn modal_key(&mut self, key: KeyEvent) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        self.modal = match modal {
            Modal::Form(mut form) => {
                self.status.clear();
                if ctrl(key, 's') {
                    match form.finish_field() {
                        Ok(()) => {
                            let (save, payload) = (form.save.clone(), form.payload());
                            self.start(Box::new(move || save(payload)));
                        }
                        Err(error) => self.status = error,
                    }
                } else if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
                    if let Err(error) = form.finish_field() {
                        self.status = error;
                    } else {
                        let count = form.visible().len();
                        let step = if key.code == KeyCode::BackTab
                            || key.modifiers.contains(KeyModifiers::SHIFT)
                        {
                            count - 1
                        } else {
                            1
                        };
                        form.selected = (form.selected + step) % count;
                    }
                } else if let Some(input) = &mut form.editing {
                    match key.code {
                        KeyCode::Esc => form.editing = None,
                        KeyCode::Enter => {
                            if let Err(error) = form.finish_field() {
                                self.status = error;
                            }
                        }
                        _ => input.key(key, false),
                    }
                } else {
                    match key.code {
                        KeyCode::Esc if !form.dirty() => return,
                        KeyCode::Esc => {
                            self.modal = Some(Modal::Confirm {
                                text: "Descartar cambios".into(),
                                action: Action::Local(Local::Discard),
                                previous: Some(Box::new(Modal::Form(form))),
                            });
                            return;
                        }
                        KeyCode::Enter | KeyCode::Char(' ') => form.change(true, true),
                        KeyCode::Left | KeyCode::Right => {
                            form.change(key.code == KeyCode::Right, false)
                        }
                        _ => {
                            form.selected = move_index(key, form.selected, form.visible().len(), 8)
                        }
                    }
                }
                Some(Modal::Form(form))
            }
            Modal::Menu {
                title,
                mut items,
                mut index,
            } => match key.code {
                KeyCode::Esc => None,
                KeyCode::Enter if index < items.len() => {
                    let (_, action) = items.remove(index);
                    self.apply(action);
                    return;
                }
                _ => {
                    index = move_index(key, index, items.len(), 10);
                    Some(Modal::Menu {
                        title,
                        items,
                        index,
                    })
                }
            },
            Modal::Edit {
                title,
                original,
                mut input,
                multiline,
                save,
            } => {
                if key.code == KeyCode::Esc && input.text == original {
                    return;
                }
                let discard = key.code == KeyCode::Esc;
                if ctrl(key, 's') || ctrl(key, 'g') || (!multiline && key.code == KeyCode::Enter) {
                    let (save, text) = (save.clone(), input.text.clone());
                    self.start(Box::new(move || save(text)));
                } else if !discard {
                    input.key(key, multiline);
                }
                let edit = Modal::Edit {
                    title,
                    original,
                    input,
                    multiline,
                    save,
                };
                if discard {
                    Some(Modal::Confirm {
                        text: "Descartar cambios".into(),
                        action: Action::Local(Local::Discard),
                        previous: Some(Box::new(edit)),
                    })
                } else {
                    Some(edit)
                }
            }
            Modal::Confirm {
                text,
                action,
                previous,
            } => match key.code {
                KeyCode::Esc => previous.map(|modal| *modal),
                KeyCode::Enter => {
                    self.apply(action);
                    return;
                }
                _ => Some(Modal::Confirm {
                    text,
                    action,
                    previous,
                }),
            },
            Modal::Reader {
                title,
                text,
                scroll,
            } => match key.code {
                KeyCode::Esc => None,
                _ => Some(Modal::Reader {
                    title,
                    text,
                    scroll: move_scroll(key, scroll, self.detail_height),
                }),
            },
        };
    }

    fn list_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('/') => self.search(),
            KeyCode::Enter | KeyCode::Down if self.page == Page::Chat && !self.sessions_visible => {
                self.sessions_visible = true;
            }
            KeyCode::Esc => {
                self.filter = Editor::default();
                self.selected = 0;
            }
            KeyCode::Enter if self.page == Page::Settings => {
                self.focus = Focus::Detail;
                self.scroll = 0;
                if self.selected_row().is_some_and(|row| {
                    matches!(
                        row.id.as_str(),
                        "profile"
                            | "general"
                            | "assistant"
                            | "plugin_builder"
                            | "voice"
                            | "dictation"
                            | "telegram"
                    )
                }) {
                    self.edit_selected_settings();
                }
            }
            KeyCode::Enter => {
                if let Some(row) = self.selected_row() {
                    if row.kind == RowKind::Chat {
                        let id = row.id.clone();
                        self.start(Box::new(move || {
                            api::select_conversation(Some(id)).map(|_| Output::Done)
                        }));
                    }
                    self.focus = Focus::Detail;
                    self.scroll = 0;
                    if row.kind == RowKind::Chat {
                        self.follow_chat = false;
                        self.anchor_message = true;
                        self.message = self
                            .messages
                            .iter()
                            .find(|e| e.conversation_id == row.id)
                            .map(|e| e.id.clone());
                        if self.message.is_none() {
                            self.status =
                                "Sesión seleccionada. Carga mensajes anteriores para localizarla."
                                    .into();
                        }
                    }
                }
            }
            _ => {
                self.selected = move_index(
                    key,
                    self.selected,
                    self.rows().len(),
                    usize::from(self.detail_height),
                );
                if self.page != Page::Chat {
                    self.scroll = 0;
                }
            }
        }
    }

    fn detail_key(&mut self, key: KeyEvent) {
        if self.page == Page::Settings && key.code == KeyCode::Enter {
            self.edit_selected_settings();
            return;
        }
        if self.page == Page::Chat {
            match key.code {
                KeyCode::Left | KeyCode::Right => {
                    if let Some(index) = self
                        .messages
                        .iter()
                        .position(|e| Some(&e.id) == self.message.as_ref())
                        .or_else(|| self.messages.len().checked_sub(1))
                    {
                        let next = if key.code == KeyCode::Left {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(self.messages.len() - 1)
                        };
                        self.message = Some(self.messages[next].id.clone());
                        self.follow_chat = false;
                        self.anchor_message = true;
                    }
                    return;
                }
                KeyCode::Char('p') => {
                    self.older();
                    return;
                }
                _ => {}
            }
        }
        if self.page == Page::Chat
            && matches!(
                key.code,
                KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End
            )
        {
            self.follow_chat = key.code == KeyCode::End;
        }
        self.scroll = move_scroll(key, self.scroll, self.detail_height);
    }

    fn selected_row(&self) -> Option<Row> {
        let rows = self.rows();
        rows.get(self.selected.min(rows.len().saturating_sub(1)))
            .cloned()
    }
}

fn merge_history(messages: &mut Vec<ChatEntry>, page: Vec<ChatEntry>) {
    let mut by_id = std::collections::BTreeMap::new();
    for entry in messages.drain(..).chain(page) {
        by_id.insert(entry.id.parse::<i64>().unwrap_or_default(), entry);
    }
    messages.extend(by_id.into_values());
    messages.sort_by(|a, b| a.message.created_at.cmp(&b.message.created_at));
}
fn catalogue_index(page: Page) -> Option<usize> {
    match page {
        Page::Plugins => Some(0),
        Page::Employees | Page::Settings => Some(1),
        _ => None,
    }
}
fn ctrl(key: KeyEvent, c: char) -> bool {
    key.code == KeyCode::Char(c) && key.modifiers.contains(KeyModifiers::CONTROL)
}
fn move_index(key: KeyEvent, index: usize, count: usize, page: usize) -> usize {
    let last = count.saturating_sub(1);
    match key.code {
        KeyCode::Up => index.saturating_sub(1),
        KeyCode::Down => index.saturating_add(1),
        KeyCode::PageUp => index.saturating_sub(page),
        KeyCode::PageDown => index.saturating_add(page),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => index,
    }
    .min(last)
}
fn move_scroll(key: KeyEvent, offset: u16, page: u16) -> u16 {
    match key.code {
        KeyCode::Up => offset.saturating_sub(1),
        KeyCode::Down => offset.saturating_add(1),
        KeyCode::PageUp => offset.saturating_sub(page),
        KeyCode::PageDown => offset.saturating_add(page),
        KeyCode::Home => 0,
        KeyCode::End => u16::MAX,
        _ => offset,
    }
}

pub(super) fn run() -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("Abre Gennie en un terminal interactivo".into());
    }
    let env = std::env::var("GENNIE_ENV").unwrap_or_else(|_| {
        if std::path::Path::new(".env").is_file() {
            ".env".into()
        } else {
            String::new()
        }
    });
    let helper = std::env::current_exe().map_err(|e| e.to_string())?;
    let helper = helper
        .into_os_string()
        .into_string()
        .map_err(|_| "Ruta de ejecutable inválida")?;
    eprintln!("Iniciando Gennie…");
    api::initialize(env, helper)?;
    let result = run_terminal();
    let shutdown = api::shutdown();
    result.and(shutdown)
}

fn run_terminal() -> Result<()> {
    let mut terminal = ratatui::try_init().map_err(|e| e.to_string())?;
    let result = (|| -> Result<()> {
        let mut app = App::new(api::snapshot()?);
        execute!(io::stdout(), EnableBracketedPaste, EnableMouseCapture)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            while !app.quit {
                app.update()?;
                if app.redraw {
                    terminal
                        .draw(|frame| app.draw(frame))
                        .map_err(|e| e.to_string())?;
                    app.redraw = false;
                }
                if event::poll(Duration::from_millis(35)).map_err(|e| e.to_string())? {
                    app.event(event::read().map_err(|e| e.to_string())?);
                }
            }
            Ok(())
        })();
        if let Some(pending) = app.pending.take() {
            let _ = pending.thread.join();
        }
        result
    })();
    let input_restored = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)
        .map_err(|e| e.to_string());
    let restored = ratatui::try_restore().map_err(|e| e.to_string());
    result.and(input_restored).and(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_selects_telegram_approval_for_the_displayed_user() {
        let mut app = App::new(Arc::new(Snapshot {
            telegram: api::TelegramOverview {
                bot_id: Some(10),
                accounts: vec![gennie_telegram::Account {
                    user_id: 90_000_000_001,
                    name: "Persona de prueba".into(),
                    username: None,
                    profile_id: None,
                    access: api::TelegramAccess::Pending,
                }],
                ..Default::default()
            },
            ..Snapshot::default()
        }));
        app.page = Page::Settings;
        app.focus = Focus::List;
        app.selected = app
            .rows()
            .iter()
            .position(|row| row.id == "telegram")
            .unwrap();
        for _ in 0..3 {
            app.event(Event::Key(KeyEvent::from(KeyCode::Enter)));
        }
        assert!(matches!(&app.modal, Some(Modal::Confirm { text, .. })
            if text == "¿Aprobar a Persona de prueba (90000000001)?"));
        assert!(app.pending.is_none());
    }

    #[test]
    fn enter_on_profile_opens_the_editor_from_settings() {
        let mut app = App::new(Arc::new(Snapshot {
            assistant_profile: Some(api::AssistantProfile {
                name: "Gennie".into(),
                ..Default::default()
            }),
            ..Default::default()
        }));
        app.page = Page::Settings;
        app.focus = Focus::List;
        app.event(Event::Key(KeyEvent::from(KeyCode::Enter)));
        assert!(matches!(&app.modal, Some(Modal::Edit { title, input, .. })
            if title == "Nombre del asistente" && input.text == "Gennie"));
    }

    #[test]
    fn builder_settings_are_visible_on_selection_and_editable_with_enter() {
        let mut app = App::new(Arc::new(Snapshot::default()));
        app.page = Page::Settings;
        app.focus = Focus::List;
        app.catalogues[1] = Some(serde_json::json!({"profiles":[{
            "id":"plugin_builder", "model":"gpt-6.2-sol", "effort":"high"
        }]}));
        app.selected = app
            .rows()
            .iter()
            .position(|row| row.id == "plugin_builder")
            .unwrap();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let screen = terminal.backend().buffer();
        let lines: Vec<String> = screen
            .content
            .chunks(160)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();
        let model = lines
            .iter()
            .position(|line| line.contains("Modelo") && line.contains("gpt-6.2-sol"))
            .expect("La selección debe mostrar el modelo guardado sin abrir un diálogo");
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Esfuerzo") && line.contains("high"))
        );
        let edit = lines
            .iter()
            .position(|line| line.contains("Editar constructor de plugins"))
            .expect("La acción de editar debe ser visible");
        assert!(
            edit < model,
            "La acción debe estar junto a los campos, no al pie del terminal"
        );
        assert!(app.modal.is_none());
        app.event(Event::Key(KeyEvent::from(KeyCode::Enter)));
        let pending = app
            .pending
            .take()
            .expect("Intro debe cargar el formulario del constructor");
        let _ = pending.result.recv_timeout(Duration::from_secs(2)).unwrap();
        pending.thread.join().unwrap();
    }

    #[test]
    fn enter_attempts_submission_and_the_draft_survives_a_backend_error() {
        let mut app = App::new(Arc::new(Snapshot::default()));
        app.draft.paste("Primer renglón", true);
        app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
        app.draft.paste("Segundo renglón", true);
        assert!(app.pending.is_none());

        app.key(KeyEvent::from(KeyCode::Enter));
        let pending = app.pending.take().expect("Intro debe intentar el envío");
        let result = pending.result.recv_timeout(Duration::from_secs(2)).unwrap();
        pending.thread.join().unwrap();

        assert!(matches!(result, Err(message) if message == "El backend no está iniciado"));
        assert_eq!(app.draft.text, "Primer renglón\nSegundo renglón");
    }

    #[test]
    fn only_the_acknowledgement_of_the_submitted_text_clears_the_draft() {
        let mut app = App::new(Arc::new(Snapshot {
            busy: true,
            ..Snapshot::default()
        }));
        app.draft.paste("Mi mensaje", true);
        app.sent = Some((0, "Mi mensaje".into()));

        let snapshot = Arc::make_mut(&mut app.snapshot);
        snapshot.acknowledgement = 1;
        snapshot.acknowledged_text = Some("Dictado".into());
        app.acknowledge_draft();
        assert_eq!(app.draft.text, "Mi mensaje");

        let snapshot = Arc::make_mut(&mut app.snapshot);
        snapshot.acknowledgement = 2;
        snapshot.acknowledged_text = Some("Mi mensaje".into());
        app.acknowledge_draft();
        assert!(app.draft.text.is_empty());
        assert!(app.sent.is_none());
    }
}
