//! Converts the plan of Neo4j into the common plan form of Tabloxide.
//!
//! `EXPLAIN` gives the plan in the field `plan` of the summary, and `PROFILE` gives it
//! in the field `profile`. A step has `operatorType`, `args`, `identifiers`, and
//! `children`. A profiled step also has `rows` and `dbHits`.

use crate::catalog::quoted_if_needed;
use crate::packstream::Value;
use crate::value::{float_text, to_json};
use tabloxide_core::{FieldGroup, HintLevel, Plan, PlanField, PlanHint, PlanStep};

/// The arguments that are fields of the complete statement, not of one step.
const TOTAL_ARGS: [&str; 7] = [
    "planner",
    "planner-impl",
    "planner-version",
    "runtime",
    "runtime-impl",
    "runtime-version",
    "version",
];

/// The arguments that the step has in its own fields, or that are not useful.
const SKIPPED_ARGS: [&str; 8] = [
    "string-representation",
    "Id",
    "EstimatedRows",
    "Rows",
    "DbHits",
    "PageCacheHits",
    "PageCacheMisses",
    "PageCacheHitRatio",
];

/// The plan as text, for the "Original" view and for the assistant. Neo4j gives a
/// table of the plan with the root step. Without it, the text is the JSON of the plan.
#[must_use]
pub fn original(plan: &Value) -> String {
    plan.get("args")
        .and_then(|args| args.get("string-representation"))
        .and_then(Value::as_str)
        .map_or_else(
            || serde_json::to_string_pretty(&to_json(plan)).unwrap_or_default(),
            str::to_owned,
        )
}

/// Makes the common plan. `is_measured` is `true` for the plan of `PROFILE`.
#[must_use]
pub fn plan(plan: &Value, is_measured: bool) -> Option<Plan> {
    let root = step(plan, is_measured)?;
    let mut hints = Vec::new();
    collect_hints(&root, "0", &[], &mut hints);
    let args = plan.get("args");
    let mut totals: Vec<PlanField> = TOTAL_ARGS
        .iter()
        .filter_map(|name| {
            let value = args?.get(name)?;
            Some(PlanField {
                name: (*name).to_owned(),
                value: text(value),
                explanation: None,
                group: FieldGroup::Step,
            })
        })
        .collect();
    if is_measured {
        let hits = total_hits(&root);
        totals.push(PlanField {
            name: "Total database hits".to_owned(),
            value: float_text(hits).trim_end_matches(".0").to_owned(),
            explanation: Some(
                "The sum of the database hits of all steps. A database hit is one unit of \
                 work of the storage, for example the read of a node or of a property."
                    .to_owned(),
            ),
            group: FieldGroup::Measured,
        });
    }
    if let Some(memory) = args.and_then(|args| args.get("GlobalMemory")) {
        totals.push(PlanField {
            name: "Global memory (bytes)".to_owned(),
            value: text(memory),
            explanation: Some("The largest memory of the statement at one time.".to_owned()),
            group: FieldGroup::Memory,
        });
    }
    Some(Plan {
        root,
        is_measured,
        total_ms: None,
        planning_ms: None,
        cost_unit: "database hits".to_owned(),
        totals,
        hints,
    })
}

fn total_hits(step: &PlanStep) -> f64 {
    step.self_cost.unwrap_or(0.0) + step.children.iter().map(total_hits).sum::<f64>()
}

/// The text of an argument value.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => float_text(*number),
        Value::Boolean(flag) => flag.to_string(),
        other => to_json(other).to_string(),
    }
}

/// The name of an operator without the suffix of the database, for example `Filter`
/// from `Filter@neo4j`.
fn operator_name(value: &Value) -> Option<String> {
    let name = value.get("operatorType")?.as_str()?;
    Some(name.split('@').next().unwrap_or(name).to_owned())
}

fn step(value: &Value, is_measured: bool) -> Option<PlanStep> {
    let operation = operator_name(value)?;
    let args = value.get("args");
    let arg = |name: &str| args.and_then(|args| args.get(name));
    let mut fields = Vec::new();
    if let Some(details) = arg("Details") {
        fields.push(PlanField::new("Details", text(details)));
    }
    if let Some(identifiers) = value.get("identifiers").and_then(Value::as_list) {
        let names: Vec<String> = identifiers.iter().map(text).collect();
        fields.push(PlanField {
            name: "Variables".to_owned(),
            value: names.join(", "),
            explanation: Some("The variables that the step gives to the next step.".to_owned()),
            group: FieldGroup::Step,
        });
    }
    if let Some(map) = args.and_then(Value::as_map) {
        for (name, item) in map {
            let is_shown = name == "Details"
                || TOTAL_ARGS.contains(&name.as_str())
                || SKIPPED_ARGS.contains(&name.as_str())
                || name == "GlobalMemory";
            if is_shown {
                continue;
            }
            let group = if name == "Memory" {
                FieldGroup::Memory
            } else {
                FieldGroup::Step
            };
            fields.push(PlanField {
                name: name.clone(),
                value: text(item),
                explanation: (name == "Memory")
                    .then(|| "The memory of the step in bytes.".to_owned()),
                group,
            });
        }
    }
    let number = |key: &str| value.get(key).and_then(Value::as_number);
    if is_measured {
        for (key, label) in [
            ("pageCacheHits", "Page cache hits"),
            ("pageCacheMisses", "Page cache misses"),
        ] {
            if let Some(count) = number(key) {
                fields.push(PlanField {
                    name: label.to_owned(),
                    value: float_text(count).trim_end_matches(".0").to_owned(),
                    explanation: Some(
                        "Reads of pages from the memory (hits) and from the disk (misses)."
                            .to_owned(),
                    ),
                    group: FieldGroup::Io,
                });
            }
        }
    }
    let children = value
        .get("children")
        .and_then(Value::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|child| step(child, is_measured))
        .collect();
    Some(PlanStep {
        explanation: explanation(&operation).map(str::to_owned),
        target: None,
        estimated_rows: arg("EstimatedRows").and_then(Value::as_number),
        actual_rows: if is_measured { number("rows") } else { None },
        loops: None,
        self_cost: if is_measured { number("dbHits") } else { None },
        self_ms: None,
        fields,
        children,
        operation,
    })
}

/// One or two sentences about an operator of Neo4j.
fn explanation(operation: &str) -> Option<&'static str> {
    Some(match operation {
        "ProduceResults" => "Gives the rows of the result to the client.",
        "AllNodesScan" => "Reads each node of the database. This is slow for a large graph.",
        "NodeByLabelScan" | "UnionNodeByLabelsScan" | "IntersectionNodeByLabelsScan" => {
            "Reads each node with a label, from the label index."
        }
        "NodeByIdSeek" | "NodeByElementIdSeek" => "Reads nodes by their ids.",
        "NodeIndexSeek" | "NodeUniqueIndexSeek" | "NodeIndexSeekByRange" => {
            "Finds nodes with an index, from the values of a property."
        }
        "NodeIndexScan" => "Reads each entry of a node index.",
        "NodeIndexContainsScan" | "NodeIndexEndsWithScan" => {
            "Reads each entry of a node index and compares the text."
        }
        "DirectedRelationshipTypeScan" | "UndirectedRelationshipTypeScan" => {
            "Reads each relationship of a type, from the type index."
        }
        "DirectedRelationshipIndexSeek" | "UndirectedRelationshipIndexSeek" => {
            "Finds relationships with an index, from the values of a property."
        }
        "Expand(All)" => "Follows the relationships of each node to the nodes at their other end.",
        "Expand(Into)" => "Finds the relationships between two nodes that it already has.",
        "OptionalExpand(All)" | "OptionalExpand(Into)" => {
            "Follows relationships as Expand does, and keeps a row without a match."
        }
        "VarLengthExpand(All)" | "VarLengthExpand(Into)" | "VarLengthExpand(Pruning)" => {
            "Follows paths of more than one relationship. A long path can give many rows."
        }
        "ShortestPath" | "StatefulShortestPath(All)" | "StatefulShortestPath(Into)" => {
            "Finds the shortest paths between nodes."
        }
        "Filter" => "Keeps the rows that match the condition.",
        "Projection" => "Calculates the expressions of each row.",
        "EagerAggregation" => {
            "Calculates the aggregates, for example count(). It reads all rows before it \
             gives the first row."
        }
        "OrderedAggregation" => "Calculates the aggregates of rows that are in sequence.",
        "Aggregation" => "Calculates the aggregates of the rows.",
        "Distinct" | "OrderedDistinct" => "Removes the rows that are the same as a row before.",
        "Sort" | "PartialSort" => "Sorts the rows.",
        "Top" | "PartialTop" => "Sorts the rows and keeps only the first rows.",
        "Limit" => "Stops after the number of rows of the limit.",
        "Skip" => "Leaves out the first rows.",
        "Apply" | "SemiApply" | "AntiSemiApply" | "SelectOrSemiApply" => {
            "Runs its right part for each row of its left part."
        }
        "CartesianProduct" => {
            "Combines each row of one part with each row of the other part. The number of \
             rows is the product of the two numbers."
        }
        "NodeHashJoin" | "ValueHashJoin" | "NodeLeftOuterHashJoin" | "NodeRightOuterHashJoin" => {
            "Joins two parts. It makes a hash table of one part and looks up each row of \
             the other part."
        }
        "Eager" => {
            "Reads all rows before the next step, so that a write does not change rows that \
             the statement still reads. This uses memory for each row."
        }
        "Unwind" => "Makes one row for each item of a list.",
        "Union" => "Gives the rows of both parts.",
        "Argument" => "Gives the row of the outer part to the inner part.",
        "Optional" => "Gives one row with NULL values if its part has no row.",
        "Create" | "CreateNode" | "CreateRelationship" => "Makes nodes or relationships.",
        "Merge" => "Finds a pattern, or makes it if it does not exist.",
        "SetProperty" | "SetProperties" | "SetNodeProperty" | "SetLabels" => {
            "Changes properties or labels."
        }
        "Delete" | "DetachDelete" => "Deletes nodes or relationships.",
        "EmptyResult" => "Reads all rows and gives none.",
        "ProcedureCall" => "Calls a procedure.",
        _ => return None,
    })
}

/// The variable and the label of a label scan, for example `m:Movie`.
fn label_scan(step: &PlanStep) -> Option<(String, String)> {
    if step.operation != "NodeByLabelScan" {
        return None;
    }
    let details = step.fields.iter().find(|field| field.name == "Details")?;
    let (variable, label) = details.value.split_once(':')?;
    Some((
        variable.trim().to_owned(),
        label.trim().trim_matches('`').to_owned(),
    ))
}

/// The first property of `variable` in a filter text, for example `released` in
/// `m.released = $autoint_0`.
fn filtered_property(filter: &str, variable: &str) -> Option<String> {
    let prefix = format!("{variable}.");
    let start = filter
        .match_indices(&prefix)
        .find(|(index, _)| {
            filter[..*index]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        })?
        .0
        + prefix.len();
    let property: String = filter[start..]
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!property.is_empty()).then_some(property)
}

fn details(step: &PlanStep) -> &str {
    step.fields
        .iter()
        .find(|field| field.name == "Details")
        .map_or("", |field| field.value.as_str())
}

/// Finds the probable causes of a slow statement. `filters` are the conditions of the
/// Filter steps above this step.
fn collect_hints(step: &PlanStep, path: &str, filters: &[&str], hints: &mut Vec<PlanHint>) {
    let mut hint = |level, title: &str, text: String| {
        hints.push(PlanHint {
            step: path.to_owned(),
            level,
            title: title.to_owned(),
            text,
        });
    };
    match step.operation.as_str() {
        "AllNodesScan" => hint(
            HintLevel::Warning,
            "The statement reads all nodes",
            "Give the node of the pattern a label, for example `(n:Person)`. Then Neo4j \
             reads only the nodes with that label."
                .to_owned(),
        ),
        "CartesianProduct" => hint(
            HintLevel::Warning,
            "Patterns without a connection",
            "The statement combines each row of one pattern with each row of the other. \
             Connect the patterns with a relationship, or use a condition that joins them."
                .to_owned(),
        ),
        "Eager" => hint(
            HintLevel::Info,
            "All rows in memory",
            "The statement reads and writes the same data. Neo4j keeps all rows in memory \
             before the write. For a large change, write in parts with CALL { … } IN \
             TRANSACTIONS."
                .to_owned(),
        ),
        _ => {}
    }
    if let Some((variable, label)) = label_scan(step)
        && let Some(property) = filters
            .iter()
            .find_map(|filter| filtered_property(filter, &variable))
    {
        let (quoted_label, quoted_property) =
            (quoted_if_needed(&label), quoted_if_needed(&property));
        hint(
            HintLevel::Info,
            "No index for the filter",
            format!(
                "Neo4j reads each node with the label `{label}` and then filters them by \
                 `{property}`. An index can find the nodes directly: `CREATE INDEX FOR \
                 (n:{quoted_label}) ON (n.{quoted_property})`."
            ),
        );
    }
    let mut below = filters.to_vec();
    if step.operation == "Filter" {
        below.push(details(step));
    }
    // A filter applies only to the steps that give it their rows.
    let below: &[&str] = if step.children.len() == 1 {
        &below
    } else {
        &[]
    };
    for (index, child) in step.children.iter().enumerate() {
        collect_hints(child, &format!("{path}.{index}"), below, hints);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packstream::Value;
    use std::collections::BTreeMap;

    /// Converts a fixture from JSON to the values of PackStream.
    fn from_json(json: &serde_json::Value) -> Value {
        match json {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(flag) => Value::Boolean(*flag),
            serde_json::Value::Number(number) => number
                .as_i64()
                .map_or_else(|| Value::Float(number.as_f64().unwrap()), Value::Integer),
            serde_json::Value::String(text) => Value::String(text.clone()),
            serde_json::Value::Array(items) => Value::List(items.iter().map(from_json).collect()),
            serde_json::Value::Object(map) => Value::Map(
                map.iter()
                    .map(|(key, item)| (key.clone(), from_json(item)))
                    .collect::<BTreeMap<_, _>>(),
            ),
        }
    }

    fn fixture(text: &str, key: &str) -> Value {
        let json: serde_json::Value = serde_json::from_str(text).unwrap();
        from_json(&json[key])
    }

    fn chain(root: &PlanStep) -> Vec<&str> {
        let mut names = vec![root.operation.as_str()];
        let mut step = root;
        while let Some(child) = step.children.first() {
            names.push(child.operation.as_str());
            step = child;
        }
        names
    }

    #[test]
    fn the_estimate_has_the_steps_and_the_estimated_rows() {
        let value = fixture(include_str!("fixtures/estimate.json"), "plan");

        let plan = plan(&value, false).unwrap();

        assert!(!plan.is_measured);
        assert_eq!(
            chain(&plan.root),
            [
                "ProduceResults",
                "Sort",
                "EagerAggregation",
                "Filter",
                "DirectedRelationshipTypeScan"
            ]
        );
        let scan = &plan.root.children[0].children[0].children[0].children[0];
        assert_eq!(scan.estimated_rows, Some(3.0));
        assert_eq!(scan.actual_rows, None);
        assert_eq!(scan.self_cost, None);
        assert_eq!(details(scan), "(p)-[anon_0:ACTED_IN]->(m)");
        assert!(scan.explanation.is_some());
        assert!(
            plan.totals
                .iter()
                .any(|field| field.name == "runtime" && field.value == "SLOTTED")
        );
        assert!(original(&value).contains("Planner COST"));
    }

    #[test]
    fn the_profile_has_the_rows_and_the_database_hits_of_each_step() {
        let value = fixture(include_str!("fixtures/profile.json"), "profile");

        let plan = plan(&value, true).unwrap();

        assert!(plan.is_measured);
        let filter = &plan.root.children[0].children[0].children[0];
        assert_eq!(filter.operation, "Filter");
        assert_eq!(filter.actual_rows, Some(1.0));
        assert_eq!(filter.self_cost, Some(3.0));
        let total = plan
            .totals
            .iter()
            .find(|field| field.name == "Total database hits")
            .unwrap();
        assert_eq!(
            total.value, "6",
            "the table of Neo4j says 6 database accesses"
        );
        assert!(original(&value).contains("Total database accesses: 6"));
        let sort = &plan.root.children[0];
        assert!(
            sort.fields
                .iter()
                .any(|field| field.name == "Memory" && field.group == FieldGroup::Memory)
        );
        assert!(
            !sort
                .fields
                .iter()
                .any(|field| field.name == "string-representation")
        );
    }

    #[test]
    fn a_scan_of_all_nodes_and_a_cartesian_product_give_hints() {
        let value = fixture(include_str!("fixtures/estimate-scans.json"), "plan");

        let plan = plan(&value, false).unwrap();

        let titles: Vec<(&str, &str)> = plan
            .hints
            .iter()
            .map(|hint| (hint.step.as_str(), hint.title.as_str()))
            .collect();
        assert_eq!(
            titles,
            [
                ("0.0", "Patterns without a connection"),
                ("0.0.0.0", "The statement reads all nodes")
            ]
        );
    }

    #[test]
    fn a_label_scan_under_a_filter_on_a_property_suggests_an_index() {
        let value = fixture(include_str!("fixtures/estimate-label-filter.json"), "plan");

        let plan = plan(&value, false).unwrap();

        assert_eq!(plan.hints.len(), 1);
        let hint = &plan.hints[0];
        assert_eq!(hint.step, "0.0.0");
        assert_eq!(hint.title, "No index for the filter");
        assert!(
            hint.text
                .contains("CREATE INDEX FOR (n:Movie) ON (n.released)"),
            "{}",
            hint.text
        );
    }

    #[test]
    fn a_property_needs_the_variable_as_a_whole_word() {
        assert_eq!(
            filtered_property("m.released = 1", "m").as_deref(),
            Some("released")
        );
        assert_eq!(
            filtered_property("am.x = 1 AND m.y = 2", "m").as_deref(),
            Some("y")
        );
        assert_eq!(filtered_property("n.x = 1", "m"), None);
    }

    #[test]
    fn a_value_without_an_operator_is_not_a_plan() {
        assert!(plan(&Value::Map(BTreeMap::new()), false).is_none());
        assert!(original(&Value::Map(BTreeMap::new())).starts_with('{'));
    }
}
