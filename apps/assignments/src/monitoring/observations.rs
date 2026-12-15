//! Lecturas acotadas. La referencia comparable y el cursor viven en la misma transacción.
use super::{Condition, Monitoring, deadlines, local, work};
use crate::execution::Policy;
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

const MAX_ROWS: usize = 1000;
const MAX_PAGES: usize = 64;
const MAX_PROGRESS: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Identity {
    Stable,
    Approximate,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Coverage {
    Complete,
    Window,
    Incomplete,
    Restart,
    Page { next: Option<String> },
    Delta { next: String },
}

pub struct Observation {
    pub identity: Option<String>,
    pub fields: BTreeMap<String, Value>,
}

pub struct Batch {
    pub identity: Identity,
    pub coverage: Coverage,
    /// Una lectura paginada comparte una versión de instantánea en todas sus páginas.
    pub version: Option<String>,
    pub rows: Vec<Observation>,
}

pub enum Read {
    Observed(Batch),
    Execution(Value),
}

#[derive(Default, Deserialize, Serialize)]
struct Progress {
    reference: Option<Snapshot>,
    #[serde(default)]
    window: Option<Snapshot>,
    staged: Option<Staged>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_cursor: Option<String>,
}

impl Progress {
    fn cursor(&self) -> Option<&str> {
        self.staged
            .as_ref()
            .and_then(|page| page.cursors.last().map(String::as_str))
            .or(self.event_cursor.as_deref())
    }
}

#[derive(Deserialize, Serialize)]
struct Staged {
    version: String,
    identity: Identity,
    rows: Rows,
    anonymous: usize,
    cursors: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    identity: Identity,
    authoritative: bool,
    #[serde(default)]
    ambiguous_absence: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_run: Option<i64>,
    rows: Rows,
}

type Rows = BTreeMap<String, Option<Row>>;

#[derive(Deserialize, Serialize)]
struct Row {
    fields: BTreeMap<String, String>,
    local: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deadline_subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deadline_subject_field: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    context: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "local::Evidence::is_empty")]
    local_evidence: local::Evidence,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    explicit_nulls: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gmail_thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    item_review: Option<ItemReview>,
    since: String,
}

#[derive(Clone, Deserialize, Serialize)]
struct ItemReview {
    since: String,
    inactivity_recorded: bool,
}

impl Row {
    fn fingerprint(&self, field: &str) -> Option<&str> {
        self.fields
            .get(field)
            .map(String::as_str)
            .or_else(|| self.explicit_nulls.contains(field).then_some("null"))
    }
}

fn hash(value: &[u8]) -> String {
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn stream(policy: &Policy) -> Result<String> {
    Ok(hash(&serde_json::to_vec(&(
        &policy.assignment.instance_id,
        policy.assignment.revision,
        &policy.target,
        &policy.arguments,
    ))?))
}

fn load(c: &SqliteConnection, policy_id: &str, stream: &str) -> Result<Progress> {
    let text: Option<String> = c
        .prepare(
            "SELECT document FROM assignment_monitoring_progress WHERE policy_id=?1 AND stream=?2",
        )?
        .query_map(params![policy_id, stream], |r| r.get(0))?
        .next()
        .transpose()?;
    Ok(text
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}

pub(crate) fn retain_reference_without_guide(
    db: &SqliteConnection,
    id: &str,
    original: &Policy,
    updated: &Policy,
    revision: u32,
) -> Result<()> {
    let previous_stream = stream(original)?;
    let mut progress = load(db, id, &previous_stream)?;
    // Solo las páginas todavía sin confirmar pueden contener datos preparados para la guía.
    progress.staged = None;
    let next_stream = stream(updated)?;
    db.execute("UPDATE assignment_monitoring_progress SET stream=?3,document=?4 WHERE policy_id=?1 AND stream=?2",
        params![id,previous_stream,next_stream,serde_json::to_string(&progress)?])?;
    db.execute("UPDATE assignment_monitoring_deadlines SET stream=?3,policy_revision=?4,assignment_revision=?5
        WHERE policy_id=?1 AND stream=?2 AND active=1 AND detected_at IS NULL",
        params![id,previous_stream,next_stream,revision,updated.assignment.revision])?;
    Ok(())
}

pub(crate) fn retain_reference_after_reconfigure(
    db: &SqliteConnection,
    id: &str,
    original: &Policy,
    updated: &Policy,
    revision: u32,
) -> Result<()> {
    let previous_stream = stream(original)?;
    let next_stream = stream(updated)?;
    let changed = db.execute(
        "UPDATE assignment_monitoring_progress SET stream=?3 WHERE policy_id=?1 AND stream=?2",
        params![id, previous_stream, next_stream],
    )?;
    if changed != 0 {
        let refresh_deadlines = original.assignment.document.preparation.interval_minutes
            != updated.assignment.document.preparation.interval_minutes
            || original.delivery != updated.delivery
            || original.until != updated.until;
        // Los vencimientos ya detectados siguen deduplicados. Los pendientes requieren evidencia
        // nueva si cambió la vigencia de la lectura o el destinatario del próximo aviso.
        db.execute("UPDATE assignment_monitoring_deadlines SET stream=?3,policy_revision=?4,assignment_revision=?5
            ,active=CASE WHEN ?6 AND detected_at IS NULL THEN 0 ELSE active END
            WHERE policy_id=?1 AND stream=?2",
            params![id,previous_stream,next_stream,revision,updated.assignment.revision,refresh_deadlines])?;
    }
    Ok(())
}

pub(crate) fn cursor(
    c: &SqliteConnection,
    policy_id: &str,
    policy: &Policy,
) -> Result<Option<String>> {
    Ok(load(c, policy_id, &stream(policy)?)?
        .cursor()
        .map(str::to_owned))
}

fn save(c: &SqliteConnection, policy_id: &str, stream: &str, progress: &Progress) -> Result<bool> {
    let document = serde_json::to_string(progress)?;
    if document.len() > MAX_PROGRESS {
        return Ok(false);
    }
    c.execute(
        "INSERT INTO assignment_monitoring_progress(policy_id,stream,document) VALUES(?1,?2,?3)
        ON CONFLICT(policy_id) DO UPDATE SET stream=excluded.stream,document=excluded.document",
        params![policy_id, stream, document],
    )?;
    Ok(true)
}

fn project(plan: &Monitoring, observation: Observation, at: &str) -> Result<Option<(String, Row)>> {
    let Some(identity) = observation.identity.filter(|id| valid_token(id, 500)) else {
        return Ok(None);
    };
    let mut row = Row {
        fields: BTreeMap::new(),
        local: BTreeMap::new(),
        deadline_subject: None,
        deadline_subject_field: None,
        context: BTreeMap::new(),
        local_evidence: local::Evidence::default(),
        explicit_nulls: BTreeSet::new(),
        gmail_thread: observation
            .fields
            .get(&plan.source.identity_field)
            .and_then(Value::as_str)
            .filter(|id| {
                id.len() <= 16 && !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
            .filter(|_| {
                plan.approved_actions
                    .iter()
                    .any(super::actions::Action::uses_observed_thread)
            })
            .map(str::to_owned),
        item_review: None,
        since: at.into(),
    };
    if plan
        .conditions
        .iter()
        .any(|condition| matches!(condition, Condition::Deadline { .. }))
    {
        let subject = ["title", "titulo"]
            .into_iter()
            .filter_map(|field| Some((field, observation.fields.get(field)?.as_str()?)))
            .find_map(|(field, title)| {
                let title = title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(120)
                    .collect::<String>();
                (!title.is_empty()).then_some((field, title))
            });
        if let Some((field, title)) = subject {
            row.deadline_subject = Some(title);
            row.deadline_subject_field = Some(field.into());
        }
    }
    let reviews_items = plan.reviews_items();
    for field in plan.required_fields() {
        if reviews_items && observation.fields.get(field) == Some(&Value::Null) {
            row.explicit_nulls.insert(field.into());
            if plan.share_with_guide.iter().any(|allowed| allowed == field) {
                row.context.insert(field.into(), Value::Null);
            }
            continue;
        }
        let Some(value) = observation.fields.get(field).filter(|v| {
            v.is_string() || v.is_number() || v.is_boolean() || deadlines::all_day_date(v).is_some()
        }) else {
            continue;
        };
        let encoded = serde_json::to_vec(value)?;
        row.fields.insert(field.into(), hash(&encoded));
        if value.as_str().is_some_and(|text| text.trim().is_empty()) && plan.conditions.iter().any(|condition| {
            matches!(condition, Condition::EmptyField { field: watched } if field == watched)
        }) {
            row.local_evidence.blank.insert(field.into());
        }
        if encoded.len() <= 256 && plan.conditions.iter().any(|condition| {
            matches!(condition, Condition::Deadline { due_at_field, status_field, .. } if field == due_at_field || field == status_field)
        }) {
            row.local.insert(field.into(), value.clone());
        }
        let message_body = plan.conditions.iter().any(|condition| {
            matches!(condition, Condition::ImportantMessage { body_field, .. } if field == body_field)
        });
        if encoded.len() <= if message_body { 100_000 } else { 4096 }
            && plan.share_with_guide.iter().any(|allowed| allowed == field)
        {
            row.context.insert(field.into(), value.clone());
        }
    }
    Ok(Some((hash(identity.as_bytes()), row)))
}

fn valid_token(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn add_rows(
    rows: &mut Rows,
    observations: Vec<Observation>,
    plan: &Monitoring,
    at: &str,
    capture: bool,
    known: Option<&Snapshot>,
) -> Result<usize> {
    let mut anonymous = 0;
    for observation in observations {
        let Some((key, mut row)) = project(plan, observation, at)? else {
            anonymous += 1;
            continue;
        };
        let has_new_body = known
            .and_then(|snapshot| snapshot.rows.get(&key))
            .and_then(Option::as_ref)
            .is_some_and(|prior| {
                plan.conditions.iter().any(|condition| {
                    let Condition::ImportantMessage { body_field, .. } = condition else {
                        return false;
                    };
                    prior
                        .fingerprint(body_field)
                        .zip(row.fingerprint(body_field))
                        .is_some_and(|(previous, current)| previous != current)
                })
            });
        if !capture
            || (!plan.reviews_items()
                && !has_new_body
                && known.is_some_and(|snapshot| {
                    snapshot.rows.contains_key(&key) || snapshot.ambiguous_absence
                }))
        {
            row.context.clear();
        }
        match rows.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(Some(row));
            }
            Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    Ok(anonymous)
}

struct Reading<'a> {
    db: &'a SqliteConnection,
    policy_id: &'a str,
    policy: &'a Policy,
    stream: &'a str,
    run_id: i64,
}

impl Reading<'_> {
    fn event(
        &self,
        key: &str,
        condition: i64,
        kind: &str,
        context: Option<Value>,
        repeatable: bool,
    ) -> Result<bool> {
        // Un mensaje que sale del ámbito y vuelve conserva la misma identidad para valorarlo.
        let transition = (kind != "semantic" || repeatable).then_some(self.run_id);
        let observation = hash(&serde_json::to_vec(&(self.stream, transition, key))?);
        let inserted = self.db.execute(
            "INSERT OR IGNORE INTO assignment_monitoring_events
            (policy_id,run_id,instance_id,observation_key,condition_index,identity_key,kind)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                self.policy_id,
                self.run_id,
                self.policy.assignment.instance_id,
                observation,
                condition,
                key,
                kind
            ],
        )?;
        if inserted > 0 && kind == "semantic" {
            let consent = self
                .policy
                .assignment
                .document
                .monitoring
                .as_ref()
                .is_some_and(|plan| plan.guide_authorized());
            work::enqueue_evaluation(self.db, self.db.last_insert_rowid(), context, consent)?;
        }
        Ok(inserted > 0)
    }

    fn message(&self, key: &str, index: usize, row: &Row, body_field: &str) -> Result<bool> {
        if !row.fields.contains_key(body_field) {
            return Ok(false);
        }
        let context = message_context(row, body_field);
        self.event(key, index as i64, "semantic", context, false)
    }

    fn record_delta(
        &self,
        plan: &Monitoring,
        at: &str,
        progress: &mut Progress,
        next: String,
        observations: Vec<Observation>,
    ) -> Result<(&'static str, Option<Value>)> {
        if progress.reference.is_some()
            || progress.window.is_some()
            || progress.staged.is_some()
            || !valid_token(&next, 2048)
            || (!observations.is_empty() && progress.cursor() == Some(&next))
            || plan
                .conditions
                .iter()
                .any(|condition| !matches!(condition, Condition::ImportantMessage { .. }))
        {
            return Ok(("reading_incomplete", None));
        }
        let baseline = progress.event_cursor.is_none();
        let mut identities = BTreeSet::new();
        let mut rows = Vec::with_capacity(observations.len());
        for observation in observations {
            let Some((key, row)) = project(plan, observation, at)? else {
                return Ok(("reading_incomplete", None));
            };
            if !identities.insert(key.clone()) {
                return Ok(("reading_incomplete", None));
            }
            rows.push((key, row));
        }
        let mut semantic = 0;
        if !baseline || plan.include_existing {
            for (key, row) in &rows {
                for (index, condition) in plan.conditions.iter().enumerate() {
                    if let Condition::ImportantMessage { body_field, .. } = condition {
                        semantic += usize::from(self.message(key, index, row, body_field)?);
                    }
                }
            }
        }
        progress.event_cursor = Some(next);
        if !save(self.db, self.policy_id, self.stream, progress)? {
            return Err("El cursor del seguimiento excede el límite del diario".into());
        }
        Ok((
            "observation_recorded",
            Some(json!({
                "coverage":"delta","identity":"stable","baseline":baseline,"received":rows.len(),"semantic":semantic
            })),
        ))
    }

    fn compare(
        &self,
        previous: Option<Snapshot>,
        mut current: Snapshot,
        anonymous: usize,
        plan: &Monitoring,
    ) -> Result<(Snapshot, Value)> {
        let baseline = previous
            .as_ref()
            .is_none_or(|old| old.identity != current.identity);
        let stable = current.identity == Identity::Stable;
        let coverage = if current.authoritative {
            "complete"
        } else {
            "window"
        };
        let ambiguous = current.rows.values().filter(|row| row.is_none()).count() + anonymous;
        let comparable =
            previous.filter(|old| !baseline && old.authoritative == current.authoritative);
        let local = if stable {
            local::Evaluation::for_reading(
                self.db,
                self.run_id,
                &self.policy.calendar,
                plan,
                comparable.as_ref().and_then(|prior| prior.local_run),
            )?
        } else {
            None
        };
        current.local_run = local.as_ref().map(|_| self.run_id);
        let baseline = baseline || comparable.is_none();
        let updates = if plan.task_updates && stable && current.authoritative && ambiguous == 0 {
            task_updates(
                plan,
                &current,
                comparable.as_ref(),
                &self.policy.assignment.document.timezone,
            )
        } else {
            None
        };
        let mut appeared = 0;
        let mut changed = 0;
        let mut absent = 0;
        let mut repeated = 0;
        let mut semantic = 0;
        let can_claim_absence = stable && current.authoritative && ambiguous == 0;

        if can_claim_absence && let Some(prior) = &comparable {
            for (key, old) in &prior.rows {
                if old.is_some() && !current.rows.contains_key(key) {
                    self.event(key, -1, "absent", None, false)?;
                    absent += 1;
                }
            }
        }

        for (key, entry) in &mut current.rows {
            let Some(row) = entry else { continue };
            let observed_at = row.since.clone();
            let old = comparable.as_ref().and_then(|prior| prior.rows.get(key));
            let earlier = old.and_then(Option::as_ref);
            if let Some(evaluation) = &local {
                evaluation.assess(
                    key,
                    &row.since,
                    &row.fields,
                    &mut row.local_evidence,
                    earlier.map(|old| local::Previous {
                        fields: &old.fields,
                        evidence: &old.local_evidence,
                    }),
                )?;
            }
            let new = comparable
                .as_ref()
                .is_some_and(|prior| !prior.ambiguous_absence && old.is_none());
            if stable && new {
                self.event(key, -1, "appeared", None, false)?;
                appeared += 1;
            }
            if stable && let Some(earlier) = earlier {
                if row.fields == earlier.fields {
                    row.since.clone_from(&earlier.since);
                    repeated += 1;
                } else if row.fields.iter().any(|(field, observed)| {
                    earlier.fields.get(field).is_some_and(|was| was != observed)
                }) {
                    self.event(key, -1, "changed", None, false)?;
                    changed += 1;
                }
            }
            for (index, condition) in plan.conditions.iter().enumerate() {
                match condition {
                    Condition::Changed { field }
                        if stable
                            && earlier
                                .and_then(|prior| prior.fields.get(field))
                                .zip(row.fields.get(field))
                                .is_some_and(|(a, b)| a != b) =>
                    {
                        self.event(key, index as i64, "changed", None, false)?;
                    }
                    Condition::ImportantMessage { body_field, .. }
                        if stable && current.authoritative =>
                    {
                        let changed = earlier
                            .and_then(|prior| prior.fingerprint(body_field))
                            .zip(row.fingerprint(body_field))
                            .is_some_and(|(prior, current)| prior != current);
                        if changed {
                            let context = message_context(row, body_field);
                            semantic += usize::from(self.event(
                                key,
                                index as i64,
                                "semantic",
                                context,
                                true,
                            )?);
                        } else if new || (baseline && plan.include_existing) {
                            semantic += usize::from(self.message(key, index, row, body_field)?);
                        }
                    }
                    Condition::RelevantItem {
                        subject_field,
                        watch_fields,
                        active_when,
                        unchanged_after_minutes,
                        ..
                    } if stable
                        && current.authoritative
                        && row
                            .fingerprint(subject_field)
                            .is_some_and(|value| value != "null") =>
                    {
                        let first = if new {
                            Some("appeared")
                        } else if baseline && plan.include_existing {
                            Some("existing")
                        } else {
                            None
                        };
                        let scope = active_when
                            .as_ref()
                            .map(|status| {
                                Ok::<_, serde_json::Error>((
                                    status.field.as_str(),
                                    hash(&serde_json::to_vec(&status.value)?),
                                ))
                            })
                            .transpose()?;
                        let active = |row: &Row| {
                            scope.as_ref().is_none_or(|(field, target)| {
                                row.fingerprint(field) == Some(target.as_str())
                            })
                        };
                        if !active(row) && !earlier.is_some_and(active) {
                            continue;
                        }
                        let minutes = unchanged_after_minutes.filter(|_| active(row));
                        let context =
                            review_item(row, earlier, watch_fields, &observed_at, minutes, first)?;
                        if let Some(context) = context {
                            semantic += usize::from(self.event(
                                key,
                                index as i64,
                                "semantic",
                                Some(context),
                                true,
                            )?);
                        }
                    }
                    _ => {}
                }
            }
            row.context.clear();
            row.gmail_thread = None;
        }

        if stable
            && !can_claim_absence
            && let Some(prior) = comparable
        {
            for (key, mut row) in prior.rows {
                if let Entry::Vacant(entry) = current.rows.entry(key) {
                    // No se confirma una racha local si la fila quedó fuera de la ventana observada.
                    if let Some(row) = &mut row {
                        row.local_evidence = local::Evidence::default();
                    }
                    entry.insert(row);
                }
            }
        }
        Ok((
            current,
            json!({"coverage":coverage,"identity":if stable{"stable"}else{"approximate"},
            "task_updates":updates,"baseline":baseline,"appeared":appeared,"changed":changed,"absent":absent,"unchanged":repeated,
            "ambiguous":ambiguous,"semantic":semantic}),
        ))
    }
}

// Una sola intervención por lectura completa. Solo se proyectan títulos de pendientes y fechas locales.
fn task_updates(
    plan: &Monitoring,
    current: &Snapshot,
    previous: Option<&Snapshot>,
    zone: &str,
) -> Option<Value> {
    let (due, status, pending) = plan.conditions.iter().find_map(|rule| match rule {
        Condition::Deadline {
            due_at_field,
            status_field,
            pending_value,
            ..
        } => Some((due_at_field, status_field, pending_value)),
        _ => None,
    })?;
    let active =
        |row: &Row| row.local.get(status).and_then(Value::as_str) == Some(pending.as_str());
    let mut total = 0;
    let timezone = jiff::tz::TimeZone::get(zone).ok()?;
    let mut overdue = 0;
    let mut undated = 0;
    let mut added = 0;
    let mut rescheduled = 0;
    let mut left = 0;
    let mut examples = Vec::new();
    for (key, row) in &current.rows {
        let row = row.as_ref()?;
        let old = previous
            .and_then(|prior| prior.rows.get(key))
            .and_then(Option::as_ref);
        if !active(row) {
            if row.local.get(status).is_some_and(Value::is_string) && old.is_some_and(active) {
                left += 1;
            }
            continue;
        }
        total += 1;
        let instant = row
            .local
            .get(due)
            .and_then(|value| deadlines::due_instant(value, &timezone))
            .map(|(timestamp, _)| timestamp);
        let late =
            instant.is_some_and(|ts| crate::schedule::epoch(&row.since).is_ok_and(|now| now >= ts));
        if instant.is_none() {
            undated += 1;
        }
        if late {
            overdue += 1;
        }
        let change = match old {
            None if previous.is_none() => "initial",
            None if previous.is_some_and(|p| !p.ambiguous_absence && !p.rows.contains_key(key)) => {
                added += 1;
                "new_pending"
            }
            Some(prior) if !active(prior) && prior.local.contains_key(status) => {
                added += 1;
                "new_pending"
            }
            Some(prior) if active(prior) && row.local.get(due) != prior.local.get(due) => {
                rescheduled += 1;
                "date_changed"
            }
            _ => continue,
        };
        if let Some(subject) = &row.deadline_subject
            && (!plan.guide_authorized()
                || row
                    .deadline_subject_field
                    .as_ref()
                    .is_some_and(|f| plan.share_with_guide.contains(f)))
        {
            let rank = instant.unwrap_or(i64::MAX);
            let position = examples.partition_point(|(key, _)| *key <= rank);
            if position < 3 {
                let date = row
                    .local
                    .get(due)
                    .and_then(|value| deadlines::opportunity_deadline(value, zone));
                examples.insert(position,(rank,json!({"subject":subject,"change":change,"overdue":late,"date":date.as_ref().map(|d|&d["fecha_local"])})));
                examples.truncate(3);
            }
        }
    }
    if (previous.is_none() && total == 0) || (previous.is_some() && added + rescheduled + left == 0)
    {
        return None;
    }
    let examples = examples
        .into_iter()
        .map(|(_, value)| value)
        .collect::<Vec<_>>();
    Some(
        json!({"event":"task_updates","initial":previous.is_none(),"pending":total,"overdue":overdue,"without_visible_date":undated,"new_pending":added,"rescheduled":rescheduled,"no_longer_pending":left,"examples":examples}),
    )
}

fn message_context(row: &Row, body_field: &str) -> Option<Value> {
    let mut context = json!(row.context);
    context.get(body_field)?;
    if let (Some(id), Some(body_hash)) = (&row.gmail_thread, row.fingerprint(body_field)) {
        context[super::actions::OBSERVED_THREAD] = json!({"id":id,"body_hash":body_hash});
    }
    Some(context)
}

fn review_item(
    row: &mut Row,
    earlier: Option<&Row>,
    watch_fields: &[String],
    at: &str,
    unchanged_after_minutes: Option<u32>,
    first: Option<&str>,
) -> Result<Option<Value>> {
    let comparable = |field: &str| {
        earlier
            .and_then(|old| old.fingerprint(field))
            .zip(row.fingerprint(field))
    };
    let changes = watch_fields
        .iter()
        .filter(|field| comparable(field).is_some_and(|(old, now)| old != now))
        .collect::<Vec<_>>();
    let same = watch_fields
        .iter()
        .all(|field| comparable(field).is_some_and(|(old, now)| old == now));
    let previous = earlier
        .and_then(|old| old.item_review.as_ref())
        .filter(|review| same && at >= review.since.as_str());
    let mut review = previous.cloned().unwrap_or_else(|| ItemReview {
        since: at.into(),
        inactivity_recorded: false,
    });
    let trigger = if first.is_some() {
        first
    } else if !changes.is_empty() {
        Some("changed")
    } else if let Some(minutes) = unchanged_after_minutes
        && previous.is_some()
        && !review.inactivity_recorded
        && schedule_seconds(at, &review.since)? >= i64::from(minutes) * 60
    {
        review.inactivity_recorded = true;
        Some("unchanged")
    } else {
        None
    };
    let context = trigger.map(|trigger| {
        json!({"fields":row.context,"trigger":trigger,
        "changed_fields":changes,"observed_since":review.since})
    });
    row.item_review = Some(review);
    Ok(context)
}

fn schedule_seconds(at: &str, since: &str) -> Result<i64> {
    Ok(crate::schedule::epoch(at)?.saturating_sub(crate::schedule::epoch(since)?))
}

pub(crate) fn commit(
    db: &SqliteConnection,
    run_id: i64,
    policy_id: &str,
    policy: &Policy,
    at: &str,
    requested: Option<&str>,
    batch: Batch,
) -> Result<(&'static str, Option<Value>)> {
    let plan = policy
        .assignment
        .document
        .monitoring
        .as_ref()
        .ok_or("Falta el contrato de seguimiento")?;
    if batch.coverage == Coverage::Incomplete || batch.rows.len() > MAX_ROWS {
        return Ok(("reading_incomplete", None));
    }
    let stream = stream(policy)?;
    let mut progress = load(db, policy_id, &stream)?;
    if progress.cursor() != requested {
        return Ok(("reading_stale", None));
    }
    if batch.coverage == Coverage::Restart {
        progress.staged = None;
        save(db, policy_id, &stream, &progress)?;
        return Ok(("reading_restarted", None));
    }
    let context = Reading {
        db,
        policy_id,
        policy,
        stream: &stream,
        run_id,
    };
    if let Coverage::Delta { next } = batch.coverage {
        if batch.identity != Identity::Stable {
            return Ok(("reading_incomplete", None));
        }
        return context.record_delta(plan, at, &mut progress, next, batch.rows);
    }
    if progress.event_cursor.is_some() {
        return Ok(("reading_incomplete", None));
    }
    let paginated = matches!(batch.coverage, Coverage::Page { .. });
    let mut stage = if paginated {
        let Some(version) = batch.version.filter(|v| valid_token(v, 512)) else {
            return Ok(("reading_incomplete", None));
        };
        match progress.staged.take() {
            Some(stage) if stage.version == version && stage.identity == batch.identity => stage,
            Some(_) => {
                save(db, policy_id, &stream, &progress)?;
                return Ok(("reading_restarted", None));
            }
            None => Staged {
                version,
                identity: batch.identity,
                rows: Rows::new(),
                anonymous: 0,
                cursors: vec![],
            },
        }
    } else if requested.is_some() {
        return Ok(("reading_incomplete", None));
    } else {
        Staged {
            version: String::new(),
            identity: batch.identity,
            rows: Rows::new(),
            anonymous: 0,
            cursors: vec![],
        }
    };

    if stage.rows.len() + stage.anonymous + batch.rows.len() > MAX_ROWS {
        return Ok(("reading_limit", None));
    }
    let authoritative = matches!(batch.coverage, Coverage::Complete | Coverage::Page { .. });
    let reference = if authoritative {
        &mut progress.reference
    } else {
        &mut progress.window
    };
    let comparable = reference.as_ref().filter(|reference| {
        reference.identity == stage.identity && reference.authoritative == authoritative
    });
    let capture = authoritative
        && stage.identity == Identity::Stable
        && (comparable.is_some() || plan.include_existing);
    stage.anonymous += add_rows(&mut stage.rows, batch.rows, plan, at, capture, comparable)?;
    if let Coverage::Page { next: Some(next) } = batch.coverage {
        if !valid_token(&next, 2048)
            || stage.cursors.contains(&next)
            || stage.cursors.len() + 1 >= MAX_PAGES
        {
            save(db, policy_id, &stream, &progress)?;
            return Ok(("reading_restarted", None));
        }
        stage.cursors.push(next);
        progress.staged = Some(stage);
        return Ok((
            if save(db, policy_id, &stream, &progress)? {
                "page_recorded"
            } else {
                "reading_limit"
            },
            None,
        ));
    }

    let ambiguous_absence = stage.anonymous > 0 || stage.rows.values().any(Option::is_none);
    let snapshot = Snapshot {
        identity: stage.identity,
        authoritative,
        ambiguous_absence,
        local_run: None,
        rows: stage.rows,
    };
    // Confirma juntos referencia, novedades, reglas locales y cola. Un límite conserva el punto previo.
    db.execute_batch("SAVEPOINT observation")?;
    if snapshot.identity == Identity::Stable {
        deadlines::refresh(
            db,
            policy_id,
            policy,
            &stream,
            run_id,
            authoritative,
            snapshot.rows.iter().map(|(key, row)| deadlines::Task {
                key,
                evidence: row.as_ref().map(|row| deadlines::Evidence {
                    fields: &row.local,
                    subject: row.deadline_subject.as_deref(),
                    subject_field: row.deadline_subject_field.as_deref(),
                    // Antes de comparar, la marca de cada fila corresponde a su página observada.
                    observed_at: &row.since,
                }),
            }),
        )?;
    }
    let (snapshot, summary) = context.compare(
        if stage.identity == Identity::Stable {
            reference.take()
        } else {
            None
        },
        snapshot,
        stage.anonymous,
        plan,
    )?;
    let within_limit = snapshot.rows.len() <= MAX_ROWS;
    if stage.identity == Identity::Stable {
        *reference = Some(snapshot);
    }
    if !within_limit || !save(db, policy_id, &stream, &progress)? {
        db.execute_batch("ROLLBACK TO observation; RELEASE observation")?;
        return Ok(("reading_limit", None));
    }
    db.execute_batch("RELEASE observation")?;
    Ok(("observation_recorded", Some(summary)))
}
