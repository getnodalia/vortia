// SPDX-License-Identifier: GPL-3.0-or-later
//! The engineering calculators as tools: what each one asks for, and one run of it.

use serde_json::{Value, json};
use vortia_eng::calc;

use super::input::{entries, maybe_text, text};

/// The calculators, each with its inputs, narrowed by a word when there is one.
pub(super) fn list(input: &Value) -> Result<Value, String> {
    let needle = maybe_text(input, "search")?
        .unwrap_or_default()
        .to_lowercase();
    let found: Vec<Value> = calc::tools()
        .iter()
        .filter(|t| {
            needle.split_whitespace().all(|word| {
                [t.id, t.title, t.summary, t.group.title()]
                    .iter()
                    .any(|s| s.to_lowercase().contains(word))
            })
        })
        .map(|t| {
            let inputs: Vec<Value> = t
                .inputs
                .iter()
                .map(|i| json!({"name": i.name, "what": i.label, "unit": i.unit, "default": i.default}))
                .collect();
            json!({"id": t.id, "title": t.title, "what": t.summary, "inputs": inputs})
        })
        .collect();
    if found.is_empty() {
        let ids: Vec<&str> = calc::tools().iter().map(|t| t.id).collect();
        return Err(format!(
            "no calculator has \"{needle}\"; there are: {}",
            ids.join(", ")
        ));
    }
    Ok(json!({"calculators": found}))
}

pub(super) fn run(input: &Value) -> Result<Value, String> {
    let id = text(input, "id")?;
    let tool = calc::find(id).ok_or_else(|| {
        format!("there is no calculator \"{id}\"; list_calculators has their ids")
    })?;
    let mut given = Vec::new();
    for (name, value) in entries(input, "inputs")? {
        let value = value
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("\"{name}\" must be a number"))?;
        given.push((name.clone(), value));
    }
    let report = tool.run(&given).map_err(|e| e.to_string())?;
    let used: serde_json::Map<String, Value> = tool
        .inputs
        .iter()
        .map(|i| {
            let value = given.iter().find(|(n, _)| n == i.name);
            let value = value.map_or(i.default, |(_, v)| *v);
            (i.name.to_owned(), json!({"value": value, "unit": i.unit}))
        })
        .collect();
    let rows: Vec<Value> = report
        .rows
        .iter()
        .map(|r| json!({"what": r.label, "value": r.value, "unit": r.unit}))
        .collect();
    Ok(json!({"calculator": tool.title, "inputs": used, "results": rows, "notes": report.notes}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_calculator_listed_runs_on_its_defaults() {
        let listed = list(&json!({})).unwrap();
        let all = listed["calculators"].as_array().unwrap();
        assert_eq!(all.len(), calc::tools().len());
        for tool in all {
            let out = run(&json!({"id": tool["id"]})).unwrap();
            assert!(!out["results"].as_array().unwrap().is_empty(), "{tool}");
        }
    }

    #[test]
    fn a_wrong_call_says_what_is_there() {
        assert!(
            list(&json!({"search": "zzz"}))
                .unwrap_err()
                .contains("there are:")
        );
        assert!(
            run(&json!({"id": "zzz"}))
                .unwrap_err()
                .contains("list_calculators")
        );
        let id = calc::tools()[0].id;
        assert!(run(&json!({"id": id, "inputs": {"nope": 1}})).is_err());
        assert!(
            run(&json!({"id": id, "inputs": {"nope": "a"}}))
                .unwrap_err()
                .contains("number")
        );
    }
}
