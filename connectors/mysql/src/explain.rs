//! Converts the tree plan of MySQL into the common plan form. `EXPLAIN FORMAT=TREE`
//! gives the estimates. `EXPLAIN ANALYZE` runs the statement and adds the measured
//! values. Each line is one step:
//!
//! ```text
//! -> Filter: (t.a > 1)  (cost=0.35 rows=1) (actual time=0.02..0.03 rows=0 loops=1)
//!     -> Table scan on t  (cost=0.35 rows=1) (actual time=0.01..0.02 rows=3 loops=1)
//! ```

use tabloxide_core::{FieldGroup, HintLevel, Plan, PlanField, PlanHint, PlanStep};

/// The number of spaces of one level of the tree.
const INDENT: usize = 4;

/// A table scan with more estimated rows than this gets a hint.
const LARGE_SCAN_ROWS: f64 = 10_000.0;

/// Removes the semicolon at the end of a statement.
#[must_use]
pub fn without_semicolon(statement: &str) -> &str {
    statement.trim().trim_end_matches(';').trim_end()
}

/// The numbers of one line.
#[derive(Debug, Default, Clone, PartialEq)]
struct Numbers {
    cost: Option<f64>,
    estimated_rows: Option<f64>,
    /// The time of the last row of one loop, in milliseconds.
    last_ms: Option<f64>,
    first_ms: Option<f64>,
    actual_rows: Option<f64>,
    loops: Option<f64>,
    never_executed: bool,
}

fn number_after(text: &str, label: &str) -> Option<f64> {
    let start = text.find(label)? + label.len();
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
        .collect();
    digits.parse().ok()
}

/// Splits a line into the description and the numbers in parentheses at its end.
fn split_line(content: &str) -> (String, Numbers) {
    let markers = [
        "  (cost=",
        " (cost=",
        " (actual time=",
        " (never executed)",
        "  (rows=",
    ];
    let cut = markers
        .iter()
        .filter_map(|marker| content.find(marker))
        .min()
        .unwrap_or(content.len());
    let (description, rest) = content.split_at(cut);
    let mut numbers = Numbers {
        never_executed: rest.contains("(never executed)"),
        ..Numbers::default()
    };
    if let Some(start) = rest.find("(cost=") {
        let group = &rest[start
            ..rest[start..]
                .find(')')
                .map_or(rest.len(), |end| start + end)];
        numbers.cost = number_after(group, "cost=");
        numbers.estimated_rows = number_after(group, "rows=");
    } else if let Some(start) = rest.find("(rows=") {
        numbers.estimated_rows = number_after(&rest[start..], "rows=");
    }
    if let Some(start) = rest.find("(actual time=") {
        let group = &rest[start..];
        let times = &group["(actual time=".len()..];
        numbers.first_ms = number_after(times, "");
        numbers.last_ms = times
            .find("..")
            .and_then(|dots| number_after(&times[dots..], ".."));
        numbers.actual_rows = number_after(group, " rows=");
        numbers.loops = number_after(group, "loops=");
    }
    (description.trim().to_owned(), numbers)
}

/// What the common operations do, for the user.
fn explanation(operation: &str) -> Option<&'static str> {
    let lower = operation.to_ascii_lowercase();
    let text = if lower.starts_with("table scan") {
        "Reads each row of the table. On a large table, an index on the filter columns can make this faster."
    } else if lower.contains("index lookup") || lower.contains("single-row index lookup") {
        "Finds the rows with an index, for one value of the index columns."
    } else if lower.contains("index range scan") {
        "Reads a range of an index, for example for a condition with < or BETWEEN."
    } else if lower.contains("index scan") || lower.contains("covering index scan") {
        "Reads each entry of an index in the sequence of the index."
    } else if lower.starts_with("filter") {
        "Removes the rows that do not match the condition."
    } else if lower.starts_with("sort") {
        "Sorts the rows. A sort of many rows can use temporary files."
    } else if lower.starts_with("nested loop") {
        "Reads the second input once for each row of the first input."
    } else if lower.starts_with("hash join") || lower.contains("hash join") {
        "Puts one input into a hash table and finds the matches of the other input in it."
    } else if lower.starts_with("aggregate") || lower.starts_with("group aggregate") {
        "Calculates aggregates, for example count or sum."
    } else if lower.starts_with("limit") {
        "Stops after the given number of rows."
    } else {
        return None;
    };
    Some(text)
}

/// Splits a description into the operation, the target, and the other fields.
fn parts(description: &str) -> (String, Option<String>, Vec<PlanField>) {
    if let Some(on) = description.find(" on ") {
        let operation = description[..on].to_owned();
        let rest = &description[on + " on ".len()..];
        let target_end = rest.find(' ').unwrap_or(rest.len());
        let target = rest[..target_end].to_owned();
        let mut tail = rest[target_end..].trim();
        let mut fields = Vec::new();
        if let Some(index) = tail.strip_prefix("using ") {
            let end = index.find(' ').unwrap_or(index.len());
            fields.push(PlanField::new("Index", &index[..end]));
            tail = index[end..].trim();
        }
        if !tail.is_empty() {
            fields.push(PlanField::new("Condition", tail));
        }
        return (operation, Some(target), fields);
    }
    if let Some(colon) = description.find(": ") {
        let operation = description[..colon].to_owned();
        let detail = description[colon + 2..].trim();
        let name = if operation.eq_ignore_ascii_case("filter") {
            "Condition"
        } else {
            "Detail"
        };
        return (operation, None, vec![PlanField::new(name, detail)]);
    }
    (description.to_owned(), None, Vec::new())
}

/// One step with its numbers, before the times without children are known.
struct Node {
    description: String,
    numbers: Numbers,
    children: Vec<Node>,
}

/// The total time of a step in milliseconds: the time of one loop times the loops.
fn total_ms(numbers: &Numbers) -> Option<f64> {
    Some(numbers.last_ms? * numbers.loops.unwrap_or(1.0))
}

fn measured_field(name: &str, value: f64) -> PlanField {
    PlanField {
        group: FieldGroup::Measured,
        ..PlanField::new(name, format_number(value))
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.0}")
    } else {
        format!("{value:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

fn step(node: Node, is_measured: bool) -> PlanStep {
    let (operation, target, mut fields) = parts(&node.description);
    let numbers = &node.numbers;
    let child_cost: f64 = node
        .children
        .iter()
        .filter_map(|child| child.numbers.cost)
        .sum();
    let child_ms: f64 = node
        .children
        .iter()
        .filter_map(|child| total_ms(&child.numbers))
        .sum();
    if let Some(cost) = numbers.cost {
        fields.push(PlanField {
            group: FieldGroup::Estimate,
            ..PlanField::new("Cost with the child steps", format_number(cost))
        });
    }
    if is_measured {
        if let Some(first) = numbers.first_ms {
            fields.push(measured_field("Time to the first row (ms)", first));
        }
        if numbers.never_executed {
            fields.push(PlanField {
                group: FieldGroup::Measured,
                ..PlanField::new("Executed", "never")
            });
        }
    }
    let self_ms = if is_measured {
        total_ms(numbers).map(|total| (total - child_ms).max(0.0))
    } else {
        None
    };
    PlanStep {
        explanation: explanation(&operation).map(str::to_owned),
        operation,
        target,
        fields,
        estimated_rows: numbers.estimated_rows,
        actual_rows: if is_measured {
            numbers.actual_rows
        } else {
            None
        },
        loops: if is_measured { numbers.loops } else { None },
        self_cost: numbers.cost.map(|cost| (cost - child_cost).max(0.0)),
        self_ms,
        children: node
            .children
            .into_iter()
            .map(|child| step(child, is_measured))
            .collect(),
    }
}

/// Reads the lines of a tree plan into nodes.
fn nodes(text: &str) -> Vec<Node> {
    // The open nodes from the root to the last node, with their depth.
    let mut stack: Vec<(usize, Node)> = Vec::new();
    let mut roots: Vec<Node> = Vec::new();
    let close = |stack: &mut Vec<(usize, Node)>, roots: &mut Vec<Node>| {
        if let Some((_, node)) = stack.pop() {
            match stack.last_mut() {
                Some((_, parent)) => parent.children.push(node),
                None => roots.push(node),
            }
        }
    };
    for line in text.lines() {
        let content = line.trim_start();
        let Some(rest) = content.strip_prefix("-> ") else {
            // A line without an arrow continues the description of the last step.
            if let Some((_, last)) = stack.last_mut()
                && !content.is_empty()
            {
                last.description.push(' ');
                last.description.push_str(content);
            }
            continue;
        };
        let depth = (line.len() - content.len()) / INDENT;
        while stack.last().is_some_and(|(open, _)| *open >= depth) {
            close(&mut stack, &mut roots);
        }
        let (description, numbers) = split_line(rest);
        stack.push((
            depth,
            Node {
                description,
                numbers,
                children: Vec::new(),
            },
        ));
    }
    while !stack.is_empty() {
        close(&mut stack, &mut roots);
    }
    roots
}

/// The hints of a plan: a scan of a large table.
fn collect_hints(step: &PlanStep, path: &str, found: &mut Vec<PlanHint>) {
    let rows = step.actual_rows.or(step.estimated_rows).unwrap_or(0.0);
    if step.operation.eq_ignore_ascii_case("table scan") && rows > LARGE_SCAN_ROWS {
        found.push(PlanHint {
            step: path.to_owned(),
            level: HintLevel::Warning,
            title: format!(
                "Full scan of {}",
                step.target.as_deref().unwrap_or("a table")
            ),
            text: "The step reads each row of a large table. If the statement filters or \
                   joins on some columns, an index on these columns can make it faster."
                .to_owned(),
        });
    }
    for (index, child) in step.children.iter().enumerate() {
        collect_hints(child, &format!("{path}.{index}"), found);
    }
}

/// Converts a tree plan into the common form. `None` if the text has no step.
#[must_use]
pub fn plan(text: &str, is_measured: bool) -> Option<Plan> {
    let mut roots = nodes(text);
    if roots.is_empty() {
        return None;
    }
    // A statement with more than one tree, for example a UNION in old versions,
    // gets a root that holds the trees.
    let root = if roots.len() == 1 {
        roots.remove(0)
    } else {
        Node {
            description: "Statement".to_owned(),
            numbers: Numbers::default(),
            children: roots,
        }
    };
    let total = if is_measured {
        total_ms(&root.numbers)
    } else {
        None
    };
    let root = step(root, is_measured);
    let mut found = Vec::new();
    collect_hints(&root, "0", &mut found);
    Some(Plan {
        root,
        is_measured,
        total_ms: total,
        planning_ms: None,
        cost_unit: "cost units".to_owned(),
        totals: Vec::new(),
        hints: found,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANALYZED: &str = "\
-> Nested loop inner join  (cost=2.70 rows=2) (actual time=0.05..0.40 rows=2 loops=1)
    -> Filter: (t.s is not null)  (cost=0.95 rows=2) (actual time=0.02..0.10 rows=2 loops=1)
        -> Table scan on t  (cost=0.95 rows=20000) (actual time=0.01..0.08 rows=2 loops=1)
    -> Single-row index lookup on u using PRIMARY (id=t.id)  (cost=0.35 rows=1) (actual time=0.10..0.12 rows=1 loops=2)
";

    #[test]
    fn a_measured_plan_has_steps_times_and_costs() {
        let plan = plan(ANALYZED, true).unwrap();

        assert!(plan.is_measured);
        assert_eq!(plan.total_ms, Some(0.40));
        let root = &plan.root;
        assert_eq!(root.operation, "Nested loop inner join");
        assert_eq!(root.children.len(), 2);
        // 0.40 - 0.10 - 0.12 * 2
        assert!((root.self_ms.unwrap() - 0.06).abs() < 1e-9);
        assert!((root.self_cost.unwrap() - 1.40).abs() < 1e-9);
        let filter = &root.children[0];
        assert_eq!(filter.operation, "Filter");
        assert_eq!(filter.fields[0].value, "(t.s is not null)");
        let scan = &filter.children[0];
        assert_eq!(scan.operation, "Table scan");
        assert_eq!(scan.target.as_deref(), Some("t"));
        let lookup = &root.children[1];
        assert_eq!(lookup.operation, "Single-row index lookup");
        assert_eq!(lookup.target.as_deref(), Some("u"));
        assert_eq!(lookup.fields[0].value, "PRIMARY");
        assert_eq!(lookup.fields[1].value, "(id=t.id)");
        assert_eq!(lookup.loops, Some(2.0));
        assert!(lookup.explanation.is_some());
        // The scan reads 2 rows. Its estimate is not a measurement.
        assert!(plan.hints.is_empty());
    }

    #[test]
    fn an_estimate_has_no_times_and_a_large_scan_gets_a_hint() {
        let estimate = "-> Filter: (t.a = 1)  (cost=2000 rows=2000)\n    -> Table scan on t  (cost=2000 rows=20000)\n";
        let plan = plan(estimate, false).unwrap();

        assert!(!plan.is_measured);
        assert_eq!(plan.total_ms, None);
        assert_eq!(plan.root.self_ms, None);
        assert_eq!(plan.root.children[0].estimated_rows, Some(20000.0));
        assert_eq!(plan.hints.len(), 1);
        assert_eq!(plan.hints[0].step, "0.0");
    }

    #[test]
    fn never_executed_steps_and_empty_text() {
        let text = "-> Limit: 1 row(s)  (cost=1 rows=1) (actual time=0.01..0.01 rows=0 loops=1)\n    -> Index scan on t using b  (cost=1 rows=1) (never executed)\n";
        let plan = plan(text, true).unwrap();
        let child = &plan.root.children[0];
        assert!(child.fields.iter().any(|field| field.value == "never"));
        assert_eq!(child.self_ms, None);
        assert!(super::plan("", false).is_none());
    }
}
