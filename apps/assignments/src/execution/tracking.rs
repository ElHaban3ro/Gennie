//! Compara lecturas completas de la misma política sin atribuir cambios anteriores a la primera.
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

const MAX_ITEMS: usize = 1000;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    group: Option<String>,
    key: String,
}

#[derive(Serialize)]
struct Seen {
    #[serde(flatten)]
    key: Key,
    unchanged_since: String,
    state: &'static str,
}

type Records<'a> = BTreeMap<Key, Option<&'a Value>>;

fn read_rows<'a>(
    records: &mut Records<'a>,
    rows: &'a [Value],
    group: Option<&str>,
    field: &str,
    count: &mut usize,
) -> Option<()> {
    *count += rows.len();
    if *count > MAX_ITEMS {
        return None;
    }
    for row in rows {
        let key = row.get(field)?.as_str()?.trim();
        if key.is_empty() || key.len() > 500 {
            return None;
        }
        let identity = Key {
            group: group.map(str::to_owned),
            key: key.to_owned(),
        };
        match records.entry(identity) {
            Entry::Vacant(entry) => {
                entry.insert(Some(row));
            }
            Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    Some(())
}

fn records(output: &Value) -> Option<Records<'_>> {
    if output["truncated"] != false
        || !matches!(
            output["tracking"]["identity"].as_str(),
            Some("stable" | "visible")
        )
    {
        return None;
    }
    let field = output["tracking"]["key"].as_str()?;
    let collection = output["data"]
        .get(output["tracking"]["collection"].as_str()?)?
        .as_array()?;
    let mut records = BTreeMap::new();
    let mut count = 0;
    if collection
        .first()
        .is_some_and(|row| row.get("item").is_some() && row.get("data").is_some())
    {
        let mut groups = BTreeSet::new();
        for batch in collection {
            let group = batch["item"].as_str()?.trim();
            if group.is_empty() || group.len() > 500 || !groups.insert(group) {
                return None;
            }
            read_rows(
                &mut records,
                batch["data"].as_array()?,
                Some(group),
                field,
                &mut count,
            )?;
        }
    } else {
        read_rows(&mut records, collection, None, field, &mut count)?;
    }
    Some(records)
}

fn compare(current: Records<'_>, previous: Option<&Value>, at: &str) -> Value {
    let prior = previous.and_then(records);
    let mut since = BTreeMap::new();
    if let Some(items) =
        previous.and_then(|output| output["follow_up_comparison"]["items"].as_array())
    {
        for item in items {
            if let (Ok(key), Some(at)) = (
                serde_json::from_value::<Key>(item.clone()),
                item["unchanged_since"].as_str(),
            ) {
                since.insert(key, at);
            }
        }
    }
    let mut items = Vec::new();
    let mut ambiguous = Vec::new();
    let mut absent = Vec::new();
    if let Some(prior) = &prior {
        absent.extend(prior.iter().filter_map(|(key, row)| {
            (row.is_some() && !current.contains_key(key)).then_some(key.clone())
        }));
    }
    for (key, row) in current {
        let Some(row) = row else {
            ambiguous.push(key);
            continue;
        };
        let (state, unchanged_since) = match prior.as_ref().map(|prior| prior.get(&key)) {
            Some(Some(Some(old))) if *old == row => {
                ("unchanged", since.get(&key).copied().unwrap_or(at))
            }
            Some(Some(Some(_))) => ("changed", at),
            Some(None) => ("appeared", at),
            _ => ("baseline", at),
        };
        items.push(Seen {
            key,
            unchanged_since: unchanged_since.to_owned(),
            state,
        });
    }
    json!({"baseline":prior.is_none(),"items":items,"ambiguous":ambiguous,"absent":absent})
}

pub(super) fn enrich(
    tx: &SqliteConnection,
    policy: &str,
    revision: u32,
    run: i64,
    at: &str,
    output: &mut Value,
) -> Result<()> {
    let Some(current) = records(output) else {
        return Ok(());
    };
    let previous: Option<String> = tx.prepare(
        "SELECT output FROM assignment_execution_runs WHERE policy_id=?1 AND policy_revision=?2 AND id<?3 AND state='succeeded' AND json_type(output,'$.follow_up_comparison')='object' ORDER BY id DESC LIMIT 1",
    )?.query_map(params![policy, revision, run], |r| r.get(0))?.next().transpose()?;
    let previous: Option<Value> = previous.map(|s| serde_json::from_str(&s)).transpose()?;
    let comparable = previous
        .as_ref()
        .filter(|old| old["tracking"] == output["tracking"]);
    let comparison = compare(current, comparable, at);
    // Mantén el resultado original si los metadatos juntos superan el límite del diario.
    if serde_json::to_vec(output)?.len() + serde_json::to_vec(&comparison)?.len() + 32 <= 128 * 1024
    {
        output["follow_up_comparison"] = comparison;
    }
    Ok(())
}
