use super::*;
use crate::{Event, Settings, codex};
use gennie_employees as employees;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread::JoinHandle,
    time::Duration,
};
pub(crate) struct Worker {
    pub receiver: Receiver,
    stopping: Arc<AtomicBool>,
    process: codex::ProcessHandle,
    handle: Option<JoinHandle<()>>,
}
impl Worker {
    #[cfg(test)]
    pub fn start(
        db: Database,
        journal: Option<Arc<dyn ConversationJournal>>,
        events: Sender<Event>,
        guide: Option<crate::notices::guidance::GuideFactory>,
    ) -> Result<Self> {
        Self::start_with_completion(
            db,
            journal,
            events,
            guide,
            None,
            None,
            crate::ModelCredentials::default(),
        )
    }
    pub fn start_with_completion(
        db: Database,
        journal: Option<Arc<dyn ConversationJournal>>,
        events: Sender<Event>,
        guide: Option<crate::notices::guidance::GuideFactory>,
        completion: Option<CompletionFactory>,
        helper: Option<std::path::PathBuf>,
        credentials: crate::ModelCredentials,
    ) -> Result<Self> {
        let (receiver, signal) = Receiver::new(db, journal);
        receiver.0.store.recover()?;
        crate::notices::Store(receiver.0.store.0.clone()).recover()?;
        let stopping = Arc::new(AtomicBool::new(false));
        let process = codex::ProcessHandle::with_credentials(credentials);
        let thread_receiver = receiver.clone();
        let thread_stopping = stopping.clone();
        let thread_process = process.clone();
        let handle = std::thread::Builder::new().name("bot-delegations".into()).spawn(move || {
            let mut warned = false;
            let mut recovering = false;
            while !thread_stopping.load(Ordering::Acquire) {
                let recovery = if recovering { thread_receiver.0.store.recover().and_then(|()|crate::notices::Store(thread_receiver.0.store.0.clone()).recover()) } else { Ok(()) };
                let result = recovery.and_then(|()| step(&thread_receiver, Some(&events), &|settings, prompt, update| {
                    if update.state==State::Completed
                        && let Some(factory)=completion.as_ref()
                        && let Some(plan)=factory(update,&thread_stopping)? {
                        let helper=helper.as_ref().ok_or("Helper de continuación ausente")?;
                        let mut server=gennie_mcp::Server::start(plan.registry,helper)?;
                        let launch=server.launch();
                        thread_receiver.0.store.record_completion_tools(update,&launch.tool_names)?;
                        let prompt=serde_json::json!({"delegation":serde_json::from_str::<serde_json::Value>(prompt)?,"completion":plan.context}).to_string();
                        let result=codex::Session::render_completion(thread_process.clone(),settings,launch,&prompt);
                        server.stop()?;
                        return result;
                    }
                    codex::Session::render_delegation(thread_process.clone(), settings, prompt)
                })).and_then(|processed| {
                    if processed { return Ok(true); }
                    let Some(journal)=thread_receiver.0.journal.as_ref() else {return Ok(false);};
                    crate::notices::step_with_measured_guide(&thread_receiver.0.store.0,journal.as_ref(),&|settings,instructions,prompt,output| {
                        codex::Session::render_scoped_message_measured(thread_process.clone(),settings,instructions,prompt,output,None)
                    },&||thread_stopping.load(Ordering::Acquire),guide.as_ref())
                });
                match result {
                    Ok(true) => { warned = false; recovering = false; continue; }
                    Ok(false) => { warned = false; recovering = false; }
                    Err(_) => {
                        recovering = true;
                        if !warned {
                            let _ = events.send(Event::HistoryWarning("No pude confirmar una actualización del bot. Conservaré el resultado sin repetir acciones ni consultas.".into()));
                            warned = true;
                        }
                    }
                }
                if recovering { let _ = signal.recv_timeout(Duration::from_millis(500)); }
                else if signal.recv().is_err() { break; }
            }
        })?;
        Ok(Self {
            receiver,
            stopping,
            process,
            handle: Some(handle),
        })
    }
    pub fn close_ingress(&self) -> Result<()> {
        *self
            .receiver
            .0
            .accepting
            .lock()
            .map_err(|_| "Entrada del bot inválida")? = false;
        Ok(())
    }
    pub fn stop(&mut self) -> Result<()> {
        let gate = self.close_ingress();
        self.stopping.store(true, Ordering::Release);
        let _ = self.receiver.0.wake.try_send(());
        self.process.cancel();
        if let Some(handle) = self.handle.take() {
            handle
                .join()
                .map_err(|_| "El worker del bot terminó inesperadamente")?;
        }
        gate
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
fn step(
    receiver: &Receiver,
    events: Option<&Sender<Event>>,
    render: &impl Fn(&Settings, &str, &Update) -> Result<String>,
) -> Result<bool> {
    let Some((update, ready)) = receiver.0.store.next()? else {
        return Ok(false);
    };
    let journal = receiver
        .0
        .journal
        .as_ref()
        .ok_or("El bot no tiene diario de conversaciones")?;
    if ready {
        if let Some(text) = receiver.0.store.deliver(&update, journal.as_ref())?
            && let Some(events) = events
        {
            let _ = events.send(Event::DelegationMessage {
                origin: update.origin.clone(),
                text,
            });
        }
        return Ok(true);
    }
    let Some(context) = journal.delegation_context(&update.origin)? else {
        receiver.0.store.discard(&update)?;
        return Ok(true);
    };
    let Ok(bot) = employees::load_by_id(&receiver.0.store.0, &update.origin.bot_id) else {
        receiver.0.store.discard(&update)?;
        return Ok(true);
    };
    let mut duration_ms = None;
    let (text, failure) = if update.needs_model() {
        match prompt(&update, &context)
            .and_then(|prompt| {
                let settings = employees::runtime_settings_by_id(&receiver.0.store.0, &bot.id)?;
                receiver.0.store.reserve_render(&update, &bot)?;
                let started = std::time::Instant::now();
                let result = render(&settings, &prompt, &update);
                duration_ms =
                    Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
                result
            })
            .and_then(|text| validate_rendered(&text))
        {
            Ok(text) => (text, None),
            Err(_) => (
                update.explanation_unavailable_message(),
                Some("render_failed"),
            ),
        }
    } else {
        (update.routine_message(), None)
    };
    let closing = !*receiver
        .0
        .accepting
        .lock()
        .map_err(|_| "Entrada del bot inválida")?;
    let failure = if closing && failure.is_some() {
        Some("interrupted")
    } else {
        failure
    };
    receiver
        .0
        .store
        .ready(&update, &text, bot.revision, failure, duration_ms)?;
    if closing {
        return Ok(true);
    }
    if let Some(text) = receiver.0.store.deliver(&update, journal.as_ref())?
        && let Some(events) = events
    {
        let _ = events.send(Event::DelegationMessage {
            origin: update.origin.clone(),
            text,
        });
    }
    Ok(true)
}
#[cfg(test)]
pub(super) fn test_step(
    receiver: &Receiver,
    render: &impl Fn(&Settings, &str) -> Result<String>,
) -> Result<bool> {
    step(receiver, None, &|settings, prompt, _| {
        render(settings, prompt)
    })
}

#[cfg(test)]
pub(super) fn test_step_with_update(
    receiver: &Receiver,
    render: &impl Fn(&Settings, &str, &Update) -> Result<String>,
) -> Result<bool> {
    step(receiver, None, render)
}
