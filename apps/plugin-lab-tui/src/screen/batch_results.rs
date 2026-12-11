use super::{Comparison, RunOrigin, Screen, move_selection, selection};
use crossterm::event::KeyCode;
use gennie_plugin_lab::{Codex, Lab, Result};
use ratatui::widgets::TableState;

pub struct BatchResults {
    pub title: String,
    task_id: i64,
    pub items: Vec<BatchItem>,
    pub selection: TableState,
    active: Option<usize>,
    reviewing: bool,
    stopping: bool,
}

pub struct BatchItem {
    pub run_id: i64,
    pub result: BatchTest,
}

pub enum BatchTest {
    Pending,
    Compared(Box<Comparison>),
    Failed(String),
}

impl BatchResults {
    pub(super) fn new(title: String, task_id: i64, run_ids: Vec<i64>) -> Self {
        Self {
            title,
            task_id,
            selection: selection(run_ids.len(), 0),
            items: run_ids
                .into_iter()
                .map(|run_id| BatchItem {
                    run_id,
                    result: BatchTest::Pending,
                })
                .collect(),
            active: None,
            reviewing: false,
            stopping: false,
        }
    }

    pub fn running(&self) -> bool {
        self.active.is_some()
    }

    pub fn can_start(&self) -> bool {
        !self.running() && !self.reviewing && self.first_pending().is_some()
    }

    fn first_pending(&self) -> Option<usize> {
        self.items
            .iter()
            .position(|item| matches!(item.result, BatchTest::Pending))
    }

    pub fn progress(&self) -> Option<(usize, usize)> {
        self.active.map(|index| (index + 1, self.items.len()))
    }

    pub fn comparison_mut(&mut self) -> Option<&mut Comparison> {
        if !self.reviewing {
            return None;
        }
        let item = self.items.get_mut(self.selection.selected()?)?;
        match &mut item.result {
            BatchTest::Compared(comparison) => Some(comparison),
            _ => None,
        }
    }

    pub(super) fn poll(&mut self, lab: &Lab, codex: &Codex) {
        let Some(index) = self.active else { return };
        let item = &mut self.items[index];
        if matches!(item.result, BatchTest::Pending) && !self.stopping {
            item.result =
                match Comparison::automatic(lab, codex, item.run_id, RunOrigin::Task(self.task_id))
                {
                    Ok(comparison) => BatchTest::Compared(Box::new(comparison)),
                    Err(error) => BatchTest::Failed(error.to_string()),
                };
        }
        if let BatchTest::Compared(comparison) = &mut item.result {
            comparison.poll(lab);
            if comparison.running() {
                return;
            }
        }
        self.active = if self.stopping {
            None
        } else {
            self.first_pending()
        };
        self.stopping = false;
    }

    pub(super) fn input(
        &mut self,
        lab: &Lab,
        codex: &Codex,
        key: KeyCode,
    ) -> Result<Option<Screen>> {
        if let Some(comparison) = self.comparison_mut() {
            if key == KeyCode::Esc && comparison.tag_cursor.is_none() {
                self.reviewing = false;
                return Ok(None);
            }
            return comparison.input(lab, codex, key);
        }
        let selected = self.selection.selected().unwrap_or(0);
        match key {
            KeyCode::Char('t') if self.can_start() => self.active = self.first_pending(),
            KeyCode::Enter => match &self.items[selected].result {
                BatchTest::Compared(comparison) if !comparison.running() => self.reviewing = true,
                BatchTest::Failed(error) => return Err(error.clone().into()),
                _ => {}
            },
            KeyCode::Esc => {
                if let Some(index) = self.active {
                    self.stopping = true;
                    if let BatchTest::Compared(comparison) = &self.items[index].result {
                        comparison.cancel();
                    }
                } else {
                    return Ok(Some(Screen::task(
                        lab,
                        self.task_id,
                        Some(self.items[selected].run_id),
                    )?));
                }
            }
            _ => move_selection(&mut self.selection, key, self.items.len()),
        }
        Ok(None)
    }
}
