//! Referencia dinámica para colecciones repartidas entre varias vistas.
use serde_json::Value;
use std::collections::{HashMap, HashSet};

// Solo acredita título, identidad, lista y recuento. El comparador sigue validando
// los otros campos y el alcance. Una observación omitida nunca cuenta como vacía.
pub(super) fn matches(data: &Value, events: &[Value], identity: &str) -> Option<usize> {
    let items = data["items"].as_array()?;
    if items.is_empty() {
        return None;
    }
    let mut labels = None;
    let mut active = None;
    let mut heading = false;
    let mut visited = HashMap::new();
    let mut ids = HashSet::new();
    let mut matched = HashSet::new();
    for event in events {
        let response = &event["response"];
        let args = &event["arguments"];
        match event["method"].as_str()? {
            "read" if response["tree_labels"].is_array() => {
                let names = response["tree_labels"].as_array()?;
                let set = names
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<HashSet<_>>>()?;
                if set.is_empty()
                    || set.len() != names.len()
                    || response["tree_items"] != set.len()
                    || labels.as_ref().is_some_and(|old| old != &set)
                {
                    return None;
                }
                labels = Some(set);
            }
            "select_treeitem" => {
                let label = args["label"].as_str()?;
                let names = labels.as_ref()?;
                if !names.contains(label)
                    || response["selected"] != true
                    || response["match_count"] != 1
                    || response["option_count"] != names.len()
                {
                    return None;
                }
                active = Some(label);
                heading = false;
            }
            "read" if response["heading"] == true => {
                heading = response["data"].as_str() == active;
            }
            "read" if args["mode"] == "grid" => {
                let label = active?;
                let grid = &response["data"];
                let rows = grid["rows"].as_array()?;
                if !heading
                    || grid["covered"] != true
                    || rows.is_empty()
                    || grid["total"] != rows.len()
                {
                    return None;
                }
                if let Some(prior) = visited.insert(label, rows)
                    && prior != rows
                {
                    return None;
                }
            }
            "inspect_popup"
                if response["changed"] == true && response["show_completed"] == true =>
            {
                // El recuento anterior corresponde a la vista filtrada.
                visited.remove(active?);
            }
            "navigate" | "tabs" | "history" | "follow" => {
                active = None;
                heading = false;
            }
            _ => {}
        }
    }
    for (&label, &rows) in &visited {
        for row in rows {
            let key = row["id"].as_str()?;
            if key.is_empty() || !ids.insert(key) {
                return None;
            }
            let mut candidates = items.iter().filter(|item| {
                item["list"] == label
                    && item[identity].as_str().is_some_and(|id| {
                        !id.is_empty()
                            && (id == key
                                || key.rsplit_once('/').is_some_and(|(_, part)| part == id))
                    })
            });
            let item = candidates.next()?;
            let title = item["title"].as_str()?;
            if !matched.insert(item[identity].as_str()?)
                || candidates.next().is_some()
                || title.trim().is_empty()
                || !row["cells"]
                    .as_array()?
                    .iter()
                    .any(|cell| cell["text"] == title)
            {
                return None;
            }
        }
    }
    (visited.len() == labels?.len() && ids.len() == items.len()).then_some(items.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn cross_checks_multiple_grids_against_the_browser() {
        let mut events =
            vec![json!({"method":"read","response":{"tree_labels":["A","B"],"tree_items":2}})];
        let mut items = Vec::new();
        for label in ["A", "B"] {
            events.push(json!({"method":"select_treeitem","arguments":{"label":label},"response":{"match_count":1,"selected":true,"option_count":2}}));
            events.push(json!({"method":"read","response":{"heading":true,"data":label}}));
            let mut rows = Vec::new();
            for i in 0..4 {
                let id = format!("{label}{i}");
                rows.push(json!({"id":format!("row/{id}"),"cells":[{"text":"Título"}]}));
                items.push(json!({"id":id,"list":label,"title":"Título"}));
            }
            events.push(json!({"method":"read","arguments":{"mode":"grid"},"response":{"data":{"total":4,"rows":rows,"covered":true}}}));
        }
        let mut data = json!({"items":items});
        assert_eq!(matches(&data, &events, "id"), Some(8));
        let mut filtered = events.clone();
        filtered[6]["response"]["data"]["rows"]
            .as_array_mut()
            .unwrap()
            .pop();
        filtered[6]["response"]["data"]["total"] = json!(3);
        filtered.push(
            json!({"method":"inspect_popup","response":{"changed":true,"show_completed":true}}),
        );
        assert_eq!(matches(&data, &filtered, "id"), None);
        filtered.push(events[6].clone());
        assert_eq!(matches(&data, &filtered, "id"), Some(8));
        let mut confirmation = events.clone();
        confirmation.push(events[6].clone());
        assert_eq!(matches(&data, &confirmation, "id"), Some(8));
        confirmation[7]["response"]["data"]["rows"][1]["id"] = json!("another");
        assert_eq!(matches(&data, &confirmation, "id"), None);
        assert_eq!(matches(&data, &events[..4], "id"), None);
        events[5]["response"]["data"] = json!("A");
        assert_eq!(matches(&data, &events, "id"), None);
        events[5]["response"]["data"] = json!("B");
        let mut duplicate = events.clone();
        duplicate[6]["response"]["data"]["rows"][2]["id"] = json!("row/B1");
        assert_eq!(matches(&data, &duplicate, "id"), None);
        data["items"][6]["title"] = json!("Otro");
        assert_eq!(matches(&data, &events, "id"), None);
    }
}
