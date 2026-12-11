use super::{BatchResults, Jobs, Screen};
use crossterm::event::KeyCode;
use gennie_plugin_lab::{Codex, Lab, Result, RunRequest, Task};

pub struct BatchSchedule {
    pub title: String,
    pub total: usize,
    pub simultaneous: usize,
    task_id: i64,
    request: RunRequest,
    launched: usize,
    cancelled: bool,
    active: Vec<Lot>,
    selected: usize,
    attempts: Vec<(usize, i64)>,
}

struct Lot {
    number: usize,
    jobs: Jobs,
}

impl BatchSchedule {
    pub(super) fn new(
        lab: &Lab,
        codex: &Codex,
        task: &Task,
        total: usize,
        simultaneous: usize,
    ) -> Result<Self> {
        let request = lab.prepare_batch(task.id, task.revision)?;
        let mut schedule = Self {
            title: task.title.clone(),
            total,
            simultaneous,
            task_id: task.id,
            request,
            launched: 0,
            cancelled: false,
            active: Vec::new(),
            selected: 0,
            attempts: Vec::new(),
        };
        schedule.fill(lab, codex)?;
        Ok(schedule)
    }

    fn fill(&mut self, lab: &Lab, codex: &Codex) -> Result<()> {
        while !self.cancelled && self.active.len() < self.simultaneous && self.launched < self.total
        {
            let jobs = Jobs::start_all(lab, codex, self.request.clone())?;
            self.launched += 1;
            self.active.push(Lot {
                number: self.launched,
                jobs,
            });
        }
        Ok(())
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.active.len(), self.attempts.len())
    }

    pub fn selected_lot(&mut self) -> (usize, &mut Jobs) {
        let lot = &mut self.active[self.selected];
        (lot.number, &mut lot.jobs)
    }

    pub(super) fn input(&mut self, key: KeyCode) {
        match key {
            KeyCode::Esc => {
                self.cancelled = true;
                for lot in &self.active {
                    lot.jobs.cancel();
                }
            }
            KeyCode::Tab => self.selected = (self.selected + 1) % self.active.len(),
            KeyCode::BackTab => {
                self.selected = (self.selected + self.active.len() - 1) % self.active.len()
            }
            _ => self.selected_lot().1.input(key),
        }
    }

    pub(super) fn poll(&mut self, lab: &Lab, codex: &Codex) -> Result<Option<Screen>> {
        let selected_number = self.active.get(self.selected).map(|lot| lot.number);
        let mut index = 0;
        while index < self.active.len() {
            if self.active[index].jobs.poll() {
                let lot = self.active.remove(index);
                let (run_id, _) = lot.jobs.run_ids()?;
                self.attempts.push((lot.number, run_id));
            } else {
                index += 1;
            }
        }
        self.fill(lab, codex)?;
        if !self.active.is_empty() {
            self.selected = self
                .active
                .iter()
                .position(|lot| Some(lot.number) == selected_number)
                .unwrap_or(0);
            return Ok(None);
        }
        self.attempts.sort_unstable_by_key(|(number, _)| *number);
        let attempts: Vec<_> = std::mem::take(&mut self.attempts)
            .into_iter()
            .map(|(_, id)| id)
            .collect();
        if attempts.len() > 1 {
            return Ok(Some(Screen::BatchResults(BatchResults::new(
                self.title.clone(),
                self.task_id,
                attempts,
            ))));
        }
        Ok(Some(Screen::task(
            lab,
            self.task_id,
            attempts.first().copied(),
        )?))
    }
}

impl Drop for BatchSchedule {
    fn drop(&mut self) {
        for lot in &self.active {
            lot.jobs.cancel();
        }
    }
}
