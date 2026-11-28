//! Converts the plan text of InfluxDB 3 into the common plan form of Tabloxide.
//!
//! InfluxDB 3 uses the query engine Apache DataFusion. `EXPLAIN` gives two rows: the
//! logical plan and the physical plan. `EXPLAIN ANALYZE` gives one row: the physical
//! plan with the metrics of each step. A plan is a text. Each line is one step, and
//! the indent of a line is the depth of its step.

use tabloxide_core::{FieldGroup, HintLevel, Plan, PlanField, PlanHint, PlanStep};

/// The row of `EXPLAIN` with the logical plan.
const LOGICAL: &str = "logical_plan";
/// The row of `EXPLAIN` with the physical plan.
const PHYSICAL: &str = "physical_plan";
/// The row of `EXPLAIN ANALYZE`.
const MEASURED: &str = "Plan with Metrics";
/// The start of the metrics at the end of a line.
const METRICS: &str = "metrics=[";
/// The spaces of one level of indent.
const INDENT: usize = 2;
/// The name of the time column of each InfluxDB table.
const TIME: &str = "time";
/// The schemas with the tables of InfluxDB itself. They have no time range.
const SYSTEM_SCHEMAS: [&str; 2] = ["system", "information_schema"];

/// One row of an `EXPLAIN` result: the plan type and the plan text.
pub type ExplainRow = (String, String);

/// The plan as the server gives it, for the "Original" view and for the assistant.
#[must_use]
pub fn original(rows: &[ExplainRow]) -> String {
    rows.iter()
        .map(|(plan_type, plan)| format!("{plan_type}\n{}\n", plan.trim_end()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Makes the common plan from the rows of `EXPLAIN`, and of `EXPLAIN ANALYZE` if the
/// server ran the statement. Returns `None` if the rows have no physical plan.
#[must_use]
pub fn plan(rows: &[ExplainRow]) -> Option<Plan> {
    let text = |name: &str| {
        rows.iter()
            .find(|(plan_type, _)| plan_type == name)
            .map(|(_, plan)| plan.as_str())
    };
    let measured = text(MEASURED);
    let root = parse_tree(measured.or_else(|| text(PHYSICAL))?)?;
    let mut hints = Vec::new();
    if let Some(logical) = text(LOGICAL) {
        hints.extend(time_range_hints(logical, &first_leaf(&root)));
    }
    collect_hints(&root, "0", &mut hints);
    Some(Plan {
        root,
        is_measured: measured.is_some(),
        total_ms: None,
        planning_ms: None,
        cost_unit: "cost units".to_owned(),
        totals: Vec::new(),
        hints,
    })
}

/// Reads the steps of a plan text. The first line is the root.
fn parse_tree(text: &str) -> Option<PlanStep> {
    // The steps whose children are not complete, with their depth.
    let mut open: Vec<(usize, PlanStep)> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let depth = (line.len() - line.trim_start().len()) / INDENT;
        while open.len() > 1
            && open
                .last()
                .is_some_and(|(open_depth, _)| *open_depth >= depth)
        {
            close_last(&mut open);
        }
        // Only the first line is the root. A later line at its depth is not a step.
        // For example, a text with a line break in the statement gives such a line.
        // Then the plan has no common form, and the user gets the original text.
        if open
            .first()
            .is_some_and(|(root_depth, _)| *root_depth >= depth)
        {
            return None;
        }
        open.push((depth, parse_step(line.trim())));
    }
    while open.len() > 1 {
        close_last(&mut open);
    }
    open.pop().map(|(_, root)| root)
}

/// Gives the last open step to its parent.
fn close_last(open: &mut Vec<(usize, PlanStep)>) {
    if open.len() < 2 {
        return;
    }
    if let Some((_, step)) = open.pop()
        && let Some((_, parent)) = open.last_mut()
    {
        parent.children.push(step);
    }
}

/// Reads one line: the operation, its settings, and its metrics.
fn parse_step(line: &str) -> PlanStep {
    let (head, metrics) = split_metrics(line);
    let (operation, detail) = match head.split_once(':') {
        Some((name, detail)) if is_name(name) => (name, detail.trim()),
        _ if is_name(head) => (head, ""),
        _ => (head, ""),
    };
    let mut step = PlanStep {
        operation: operation.to_owned(),
        target: None,
        explanation: explanation(operation).map(str::to_owned),
        fields: Vec::new(),
        estimated_rows: None,
        actual_rows: None,
        loops: None,
        self_cost: None,
        self_ms: None,
        children: Vec::new(),
    };
    for part in split_top_level(detail) {
        let (name, value) = named(part).unwrap_or((unnamed_field(operation), part));
        step.fields.push(PlanField::new(name, value));
    }
    for part in metrics.map(split_top_level).unwrap_or_default() {
        let Some((name, value)) = named(part) else {
            continue;
        };
        match name {
            "output_rows" => step.actual_rows = count(value),
            // The time of the step alone. DataFusion adds the times of all partitions.
            "elapsed_compute" => step.self_ms = milliseconds(value),
            _ => step.fields.push(PlanField {
                name: name.to_owned(),
                value: value.to_owned(),
                explanation: metric_explanation(name).map(str::to_owned),
                group: metric_group(name),
            }),
        }
    }
    step
}

/// `true` for the name of an operation, for example `SortExec`.
fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Splits a line into the part before the metrics and the content of the metrics.
fn split_metrics(line: &str) -> (&str, Option<&str>) {
    let Some(start) = line.rfind(METRICS) else {
        return (line, None);
    };
    let Some(metrics) = line[start + METRICS.len()..].strip_suffix(']') else {
        return (line, None);
    };
    let head = line[..start].trim_end().trim_end_matches(',');
    (head, Some(metrics))
}

/// Splits `text` at each `, ` that is not in brackets.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    for (index, c) in text.char_indices() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// Reads `name=value`. An expression such as `a@0 = 5` is not a named value.
fn named(part: &str) -> Option<(&str, &str)> {
    let (name, value) = part.split_once('=')?;
    is_name(name).then_some((name, value))
}

/// The name of a setting that the plan text gives without a name.
fn unnamed_field(operation: &str) -> &'static str {
    match operation {
        "FilterExec" => "predicate",
        "DeduplicateExec" | "SortPreservingMergeExec" => "sort key",
        _ => "expression",
    }
}

/// Reads a count, for example `42` or `5.10 K`.
fn count(text: &str) -> Option<f64> {
    let (number, unit) = match text.split_once(' ') {
        Some((number, unit)) => (number, unit),
        None => (text, ""),
    };
    let factor = match unit {
        "" => 1.0,
        "K" => 1e3,
        "M" => 1e6,
        "B" | "G" => 1e9,
        "T" => 1e12,
        _ => return None,
    };
    number.parse::<f64>().ok().map(|number| number * factor)
}

/// Reads a duration, for example `19.91µs` or `1.25ms`, in milliseconds.
fn milliseconds(text: &str) -> Option<f64> {
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (number, unit) = text.split_at(split);
    let factor = match unit {
        "ns" => 1e-6,
        "µs" | "us" => 1e-3,
        "ms" => 1.0,
        "s" => 1e3,
        _ => return None,
    };
    number.parse::<f64>().ok().map(|number| number * factor)
}

fn metric_group(name: &str) -> FieldGroup {
    match name {
        "peak_mem_used" | "spill_count" | "spilled_bytes" | "spilled_rows" => FieldGroup::Memory,
        "output_bytes" | "bytes_scanned" | "file_open_errors" | "file_scan_errors" => {
            FieldGroup::Io
        }
        _ => FieldGroup::Measured,
    }
}

fn metric_explanation(name: &str) -> Option<&'static str> {
    Some(match name {
        "output_bytes" => "The size of the rows that the step gave to the next step.",
        "output_batches" => "The number of row groups that the step gave to the next step.",
        "spill_count" => "How many times the step wrote data to disk because the memory was full.",
        "spilled_bytes" => "The size of the data that the step wrote to disk.",
        "spilled_rows" => "The number of rows that the step wrote to disk.",
        "peak_mem_used" => "The largest quantity of memory that the step used.",
        "num_dupes" => {
            "The number of rows that had the same tags and the same time as a newer row."
        }
        "selectivity" => "The part of the rows that the filter kept.",
        "reduction_factor" => "The number of groups as a part of the number of input rows.",
        "fetch_time" => "The time that the step waited for rows of the step before it.",
        "repartition_time" => "The time to put the rows into partitions.",
        "send_time" => "The time to give the rows to the next step.",
        "bytes_scanned" => "The size of the file data that the step read.",
        "row_groups_pruned_statistics" => {
            "The row groups of Parquet files that the step did not read, because their \
             statistics show that no row can match."
        }
        _ => return None,
    })
}

/// One or two sentences about an operation of DataFusion or of InfluxDB.
fn explanation(operation: &str) -> Option<&'static str> {
    Some(match operation {
        "RecordBatchesExec" => {
            "Reads rows that are in the memory of the server and not yet in a file. These \
             are the newest rows."
        }
        "ParquetExec" | "DataSourceExec" => {
            "Reads rows from Parquet files. InfluxDB 3 keeps older rows in such files."
        }
        "DeduplicateExec" => {
            "Removes rows with the same tags and the same time. The newest row stays. \
             InfluxDB needs this step when a point was written more than once."
        }
        "FilterExec" => "Keeps the rows that match the condition.",
        "ProjectionExec" => "Calculates the output columns of each row.",
        "AggregateExec" => {
            "Calculates the aggregates of each group. The mode Partial calculates in each \
             partition, and a Final mode combines the partitions."
        }
        "SortExec" => "Sorts the rows. With TopK, it keeps only the first rows of the sort.",
        "SortPreservingMergeExec" => "Combines sorted partitions into one sorted result.",
        "RepartitionExec" => {
            "Puts the rows into partitions, so that more than one processor core can work."
        }
        "CoalescePartitionsExec" => "Combines all partitions into one, without a sort.",
        "CoalesceBatchesExec" => "Combines small groups of rows into larger groups.",
        "UnionExec" => "Gives the rows of all its inputs, one input after the other.",
        "ProgressiveEvalExec" => {
            "Reads its sorted inputs one after the other, and stops when it has the rows \
             that the statement needs."
        }
        "GlobalLimitExec" | "LocalLimitExec" => "Stops after the number of rows of the limit.",
        "HashJoinExec" => {
            "Joins two inputs. It makes a hash table of one input and looks up each row \
             of the other input."
        }
        "SortMergeJoinExec" | "SortMergeJoin" => {
            "Joins two inputs that are sorted by the join key."
        }
        "NestedLoopJoinExec" => {
            "Joins two inputs by a comparison of each row of one input with each row of \
             the other input."
        }
        "CrossJoinExec" => "Combines each row of one input with each row of the other input.",
        "WindowAggExec" | "BoundedWindowAggExec" => "Calculates window functions.",
        "GapFillExec" => "Adds rows for the time intervals that have no data.",
        "EmptyExec" => "Gives no rows.",
        "PlaceholderRowExec" => "Gives one row without a table, for a statement without FROM.",
        _ => return None,
    })
}

/// The path of the first step that has no child step. It is a step that reads data.
fn first_leaf(root: &PlanStep) -> String {
    let mut path = "0".to_owned();
    let mut step = root;
    while let Some(child) = step.children.first() {
        path.push_str(".0");
        step = child;
    }
    path
}

/// Finds the tables that the statement reads for all times. A read without a
/// condition on `time` reads all data of the table.
///
/// The physical plan does not name its tables. Thus the hint of the only table goes
/// to `leaf`, the step that reads the data. With more than one table, each hint goes
/// to the root.
fn time_range_hints(logical: &str, leaf: &str) -> Vec<PlanHint> {
    let scans: Vec<&str> = logical
        .lines()
        .filter_map(|line| line.trim().strip_prefix("TableScan: "))
        .collect();
    let step = if scans.len() == 1 { leaf } else { "0" };
    scans
        .into_iter()
        .filter_map(|scan| {
            let (table, settings) = scan.split_once(' ').unwrap_or((scan, ""));
            let is_system_table = SYSTEM_SCHEMAS
                .iter()
                .any(|schema| table.starts_with(&format!("{schema}.")));
            let has_time_filter = split_top_level(settings)
                .into_iter()
                .filter_map(named)
                .any(|(name, value)| name.ends_with("filters") && has_time_column(value, table));
            (!is_system_table && !has_time_filter).then(|| PlanHint {
                step: step.to_owned(),
                level: HintLevel::Warning,
                title: "No time range".to_owned(),
                text: format!(
                    "The statement reads the table `{table}` for all times. Add a condition \
                     on `time`, for example `WHERE time >= now() - INTERVAL '1 day'`."
                ),
            })
        })
        .collect()
}

/// Removes the texts in quotes, so that a value such as `'time'` is not a column.
fn without_literals(text: &str) -> String {
    let mut kept = String::new();
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None => kept.push(c),
        }
    }
    kept
}

/// `true` if the filter text names the time column of `table`.
fn has_time_column(filters: &str, table: &str) -> bool {
    let qualified = format!("{table}.{TIME}");
    without_literals(filters)
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.')))
        .any(|word| word == TIME || word == qualified)
}

fn collect_hints(step: &PlanStep, path: &str, hints: &mut Vec<PlanHint>) {
    let spills = step
        .fields
        .iter()
        .find(|field| field.name == "spill_count")
        .and_then(|field| count(&field.value))
        .unwrap_or(0.0);
    if spills > 0.0 {
        hints.push(PlanHint {
            step: path.to_owned(),
            level: HintLevel::Warning,
            title: "The step wrote data to disk".to_owned(),
            text: "The step needed more memory than the server permits. Use a smaller time \
                   range, select fewer columns, or make fewer groups."
                .to_owned(),
        });
    }
    for (index, child) in step.children.iter().enumerate() {
        collect_hints(child, &format!("{path}.{index}"), hints);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(json: &str) -> Vec<ExplainRow> {
        let rows: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        rows.iter()
            .map(|row| {
                (
                    row["plan_type"].as_str().unwrap().to_owned(),
                    row["plan"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn estimate() -> Vec<ExplainRow> {
        fixture(include_str!("fixtures/estimate.json"))
    }

    fn measured() -> Vec<ExplainRow> {
        fixture(include_str!("fixtures/measured.json"))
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

    fn field<'a>(step: &'a PlanStep, name: &str) -> Option<&'a str> {
        step.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.value.as_str())
    }

    #[test]
    fn the_original_text_has_each_plan_with_its_name() {
        let text = original(&estimate());

        assert!(text.starts_with("logical_plan\nSort: home.room ASC NULLS LAST\n"));
        assert!(text.contains("\n\nphysical_plan\nSortPreservingMergeExec: "));
    }

    #[test]
    fn the_estimate_plan_has_the_steps_of_the_physical_plan() {
        let plan = plan(&estimate()).unwrap();

        assert!(!plan.is_measured);
        assert_eq!(
            chain(&plan.root),
            [
                "SortPreservingMergeExec",
                "SortExec",
                "AggregateExec",
                "RepartitionExec",
                "AggregateExec",
                "FilterExec",
                "RepartitionExec",
                "ProjectionExec",
                "DeduplicateExec",
                "SortExec",
                "FilterExec",
                "RecordBatchesExec",
            ]
        );
        assert_eq!(plan.root.actual_rows, None);
        assert_eq!(plan.root.self_ms, None);
        assert!(plan.root.explanation.is_some());
    }

    #[test]
    fn a_step_has_its_settings_as_fields() {
        let plan = plan(&estimate()).unwrap();
        let aggregate = &plan.root.children[0].children[0];
        let filter = &aggregate.children[0].children[0].children[0];

        assert_eq!(field(aggregate, "mode"), Some("FinalPartitioned"));
        assert_eq!(field(aggregate, "gby"), Some("[room@0 as room]"));
        assert_eq!(field(aggregate, "aggr"), Some("[avg(home.temp)]"));
        assert_eq!(
            field(&plan.root, "sort key"),
            Some("[room@0 ASC NULLS LAST]")
        );
        assert!(field(filter, "predicate").unwrap().starts_with("time@2 > "));
        assert_eq!(field(filter, "projection"), Some("[room@0, temp@1]"));
    }

    #[test]
    fn the_measured_plan_has_the_rows_and_the_time_of_each_step() {
        let plan = plan(&measured()).unwrap();
        let aggregate = &plan.root.children[0].children[0];

        assert!(plan.is_measured);
        assert_eq!(plan.root.actual_rows, Some(2.0));
        assert!(plan.root.self_ms.unwrap() > 0.0);
        assert!(plan.root.self_ms.unwrap() < 1.0);
        assert_eq!(field(aggregate, "mode"), Some("FinalPartitioned"));
        let memory = aggregate
            .fields
            .iter()
            .find(|field| field.name == "peak_mem_used")
            .unwrap();
        assert_eq!(memory.group, FieldGroup::Memory);
        assert!(memory.explanation.is_some());
        assert_eq!(
            field(aggregate, "output_rows"),
            None,
            "the rows are not a field"
        );
        assert_eq!(chain(&plan.root).len(), 12);
    }

    #[test]
    fn a_step_can_have_more_than_one_child() {
        let text = "UnionExec, metrics=[output_rows=30.00 K, elapsed_compute=2.70ms]\n  \
                    ProjectionExec: expr=[a@0 as a], metrics=[output_rows=81, elapsed_compute=6.93µs]\n    \
                    RecordBatchesExec: chunks=1, metrics=[output_rows=81, elapsed_compute=1ns]\n  \
                    ParquetExec: file_groups={1 group: [[a.parquet]]}, projection=[a], metrics=[output_rows=29.92 K, elapsed_compute=1.5s]\n";

        let root = parse_tree(text).unwrap();

        assert_eq!(root.operation, "UnionExec");
        assert_eq!(root.actual_rows, Some(30_000.0));
        assert_eq!(root.self_ms, Some(2.7));
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].children[0].operation, "RecordBatchesExec");
        assert_eq!(root.children[1].operation, "ParquetExec");
        assert_eq!(root.children[1].self_ms, Some(1500.0));
        assert_eq!(
            field(&root.children[1], "file_groups"),
            Some("{1 group: [[a.parquet]]}")
        );
    }

    #[test]
    fn a_count_and_a_duration_have_units() {
        assert_eq!(count("42"), Some(42.0));
        assert_eq!(count("5.10 K"), Some(5100.0));
        assert_eq!(count("1.5 M"), Some(1_500_000.0));
        assert_eq!(count("many"), None);
        assert_eq!(milliseconds("695ns"), Some(0.000_695));
        assert_eq!(milliseconds("2us"), Some(0.002));
        assert_eq!(milliseconds("3.43ms"), Some(3.43));
        assert_eq!(milliseconds("soon"), None);
    }

    #[test]
    fn a_table_scan_without_a_time_condition_gives_a_hint() {
        let with_time = plan(&estimate()).unwrap();
        let without_time = plan(&fixture(include_str!("fixtures/estimate-no-time.json"))).unwrap();

        assert!(with_time.hints.is_empty(), "{:?}", with_time.hints);
        assert_eq!(without_time.hints.len(), 1);
        let hint = &without_time.hints[0];
        assert_eq!(hint.title, "No time range");
        assert!(hint.text.contains("`home`"));
        assert_eq!(hint.step, "0.0.0.0.0.0.0.0", "the step that reads the data");
    }

    #[test]
    fn a_filter_on_a_different_column_is_not_a_time_condition() {
        let logical = "Filter: home.room = Utf8(\"Kitchen\")\n  \
                       TableScan: home projection=[room, temp], partial_filters=[home.room = Dictionary(Int32, Utf8(\"Kitchen\")), home.uptime > Int64(1)]\n\
                       TableScan: system.queries projection=[id]";

        let hints = time_range_hints(logical, "0");

        assert_eq!(hints.len(), 1, "the system table gets no hint");
        assert!(hints[0].text.contains("`home`"));
    }

    #[test]
    fn a_text_value_with_the_word_time_is_not_a_time_condition() {
        let logical = "TableScan: home projection=[room], partial_filters=[home.room = Dictionary(Int32, Utf8(\"time\")), home.note = Utf8('time')]";

        assert_eq!(time_range_hints(logical, "0.1").len(), 1);
    }

    #[test]
    fn a_table_with_a_dot_in_its_name_is_a_table_of_the_user() {
        let logical = "TableScan: cpu.load projection=[usage]";

        let hints = time_range_hints(logical, "0.1");

        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].step, "0.1");
    }

    #[test]
    fn the_hints_of_two_tables_go_to_the_root() {
        let logical = "Inner Join: a.time = b.time\n  TableScan: cpu projection=[time]\n  TableScan: home projection=[time]";

        let hints = time_range_hints(logical, "0.0.0");

        assert_eq!(hints.len(), 2);
        assert!(hints.iter().all(|hint| hint.step == "0"));
    }

    #[test]
    fn a_plan_text_with_a_second_line_at_the_depth_of_the_root_has_no_common_form() {
        // The server writes a text value as it is. A line break in the value gives
        // lines that are not steps. This is a real plan of `WHERE note = 'a⏎b'`.
        let text = "FilterExec: note@2 = a\nb AND note@2 = a\nb\n  RepartitionExec: partitioning=RoundRobinBatch(16), input_partitions=1\n    RecordBatchesExec: chunks=1\n";
        let rows = vec![(PHYSICAL.to_owned(), text.to_owned())];

        assert!(parse_tree(text).is_none());
        assert!(plan(&rows).is_none());
        assert!(original(&rows).contains("b AND note@2 = a"));
    }

    #[test]
    fn a_step_that_wrote_to_disk_gives_a_hint() {
        let text = "SortExec: expr=[a@0 ASC], metrics=[output_rows=9, elapsed_compute=1s, spill_count=2]\n  \
                    EmptyExec, metrics=[output_rows=0, elapsed_compute=1ns, spill_count=0]\n";
        let rows = vec![(MEASURED.to_owned(), text.to_owned())];

        let plan = plan(&rows).unwrap();

        assert_eq!(plan.hints.len(), 1);
        assert_eq!(plan.hints[0].step, "0");
        assert_eq!(plan.hints[0].title, "The step wrote data to disk");
    }

    #[test]
    fn rows_without_a_physical_plan_give_no_plan() {
        let rows = vec![(LOGICAL.to_owned(), "TableScan: home".to_owned())];

        assert!(plan(&rows).is_none());
        assert!(plan(&[]).is_none());
    }
}
