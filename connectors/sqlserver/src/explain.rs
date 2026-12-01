//! The plans of SQL Server. `SET SHOWPLAN_XML ON` gives the estimated plan without a
//! run. `SET STATISTICS XML ON` runs the statement and adds the measured values.
//! Both give the plan as an XML showplan, which this module converts into the
//! common plan form.

use crate::connect::Conn;
use crate::worker::{self, Signal, Stopped};
use futures_util::TryStreamExt;
use quick_xml::events::{BytesStart, Event};
use tabloxide_core::{FieldGroup, HintLevel, Plan, PlanField, PlanHint, PlanStep, QueryError};
use tiberius::QueryItem;

/// The name of the result column that has a showplan.
const SHOWPLAN_COLUMN: &str = "Microsoft SQL Server 2005 XML Showplan";

/// Removes the semicolon at the end of a statement.
#[must_use]
pub fn without_semicolon(statement: &str) -> &str {
    statement.trim().trim_end_matches(';').trim_end()
}

/// Runs a batch and reads its rows. Only the result sets with a showplan count.
async fn plans_of(
    conn: &mut Conn,
    signal: &mut Signal,
    sql: &str,
) -> Result<Vec<String>, PlanFailure> {
    let answer = signal
        .guard(async {
            let mut stream = conn.simple_query(sql).await?;
            let mut plans = Vec::new();
            let mut is_plan = false;
            while let Some(item) = stream.try_next().await? {
                match item {
                    QueryItem::Metadata(meta) => {
                        is_plan = meta
                            .columns()
                            .first()
                            .is_some_and(|column| column.name() == SHOWPLAN_COLUMN);
                    }
                    QueryItem::Row(row) if is_plan => {
                        if let Some(text) = row.get::<&str, _>(0) {
                            plans.push(text.to_owned());
                        }
                    }
                    QueryItem::Row(_) => {}
                }
            }
            Ok::<_, tiberius::error::Error>(plans)
        })
        .await;
    match answer {
        Ok(Ok(plans)) => Ok(plans),
        Ok(Err(error)) => Err(PlanFailure::Error(worker::query_error(&error, sql))),
        Err(Stopped) => Err(PlanFailure::Stopped),
    }
}

enum PlanFailure {
    Error(QueryError),
    Stopped,
}

/// Turns on the plan option, runs the statement, and turns the option off again,
/// also after a failure. Returns the showplan XML.
///
/// # Errors
///
/// Returns the error of the statement, or the error of a stop.
pub async fn run(
    conn: &mut Conn,
    signal: &mut Signal,
    option: &str,
    statement: &str,
) -> Result<String, QueryError> {
    let on = format!("SET {option} ON");
    let off = format!("SET {option} OFF");
    let result = match plans_of(conn, signal, &on).await {
        Ok(_) => plans_of(conn, signal, statement).await,
        Err(failure) => Err(failure),
    };
    let result = match result {
        Err(PlanFailure::Stopped) => Err(match worker::attention(conn).await {
            Ok(()) => signal.error(),
            Err(error) => error,
        }),
        Err(PlanFailure::Error(error)) => Err(error),
        Ok(plans) => Ok(plans),
    };
    // The option stays on in the session until it is off. A failure of this
    // statement is not more important than the result.
    if let Ok(stream) = conn.simple_query(off.as_str()).await {
        let _ = stream.into_results().await;
    }
    let plans = result?;
    Ok(plans.join("\n"))
}

/// One element of the XML document, with its attributes and its child elements.
#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
}

impl Element {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn number(&self, name: &str) -> Option<f64> {
        self.attribute(name)?.parse().ok()
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|child| child.name == name)
    }

    /// The first descendant with the name `name`, in document sequence.
    fn find(&self, name: &str) -> Option<&Element> {
        self.children.iter().find_map(|child| {
            if child.name == name {
                Some(child)
            } else {
                child.find(name)
            }
        })
    }

    /// Each descendant with the name `name`.
    fn find_all<'a>(&'a self, name: &str, found: &mut Vec<&'a Element>) {
        for child in &self.children {
            if child.name == name {
                found.push(child);
            }
            child.find_all(name, found);
        }
    }

    /// The descendants of the operator that are not in a child operator.
    fn own<'a>(&'a self, name: &str, found: &mut Vec<&'a Element>) {
        for child in &self.children {
            if child.name == "RelOp" {
                continue;
            }
            if child.name == name {
                found.push(child);
            }
            child.own(name, found);
        }
    }

    /// The operators directly below this operator.
    fn child_operators(&self) -> Vec<&Element> {
        fn collect<'a>(element: &'a Element, found: &mut Vec<&'a Element>) {
            for child in &element.children {
                if child.name == "RelOp" {
                    found.push(child);
                } else {
                    collect(child, found);
                }
            }
        }
        let mut found = Vec::new();
        collect(self, &mut found);
        found
    }
}

/// The local name of an element, without its namespace prefix.
fn local_name(start: &BytesStart<'_>) -> String {
    start.local_name().as_ref().to_owned()
}

fn element_of(start: &BytesStart<'_>) -> Element {
    let attributes = start
        .attributes()
        .filter_map(Result::ok)
        .map(|attribute| {
            let key = attribute.key.local_name().as_ref().to_owned();
            let value = attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|value| value.into_owned())
                .unwrap_or_default();
            (key, value)
        })
        .collect();
    Element {
        name: local_name(start),
        attributes,
        children: Vec::new(),
    }
}

/// Reads an XML document into elements. `None` if the text is not XML.
fn parse(text: &str) -> Option<Element> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut stack = vec![Element::default()];
    loop {
        match reader.read_event().ok()? {
            Event::Start(start) => stack.push(element_of(&start)),
            Event::Empty(start) => {
                let element = element_of(&start);
                stack.last_mut()?.children.push(element);
            }
            Event::End(_) => {
                let element = stack.pop()?;
                stack.last_mut()?.children.push(element);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() == 1 { stack.pop() } else { None }
}

/// The measured values of an operator: the rows, the executions, and the time,
/// over all threads.
struct Measured {
    rows: f64,
    executions: f64,
    elapsed_ms: Option<f64>,
}

/// A step without measured values, for example `Compute Scalar`, passes the rows of
/// its first child. It gets the values of that child.
fn measured(operator: &Element) -> Option<Measured> {
    let Some(info) = operator.child("RunTimeInformation") else {
        return operator
            .child_operators()
            .first()
            .and_then(|child| measured(child));
    };
    let threads: Vec<&Element> = info
        .children
        .iter()
        .filter(|child| child.name == "RunTimeCountersPerThread")
        .collect();
    if threads.is_empty() {
        return None;
    }
    let sum = |name: &str| {
        threads
            .iter()
            .filter_map(|thread| thread.number(name))
            .sum()
    };
    let elapsed_ms = threads
        .iter()
        .filter_map(|thread| thread.number("ActualElapsedms"))
        .reduce(f64::max);
    Some(Measured {
        rows: sum("ActualRows"),
        executions: sum("ActualExecutions"),
        elapsed_ms,
    })
}

fn field(name: &str, value: impl Into<String>, group: FieldGroup) -> PlanField {
    PlanField {
        group,
        ..PlanField::new(name, value)
    }
}

/// The table and the index of the first object of an operator, for example
/// `[dbo].[item]` and `[PK_item]`.
fn target(operator: &Element) -> (Option<String>, Option<String>) {
    let mut objects = Vec::new();
    operator.own("Object", &mut objects);
    let Some(object) = objects.first() else {
        return (None, None);
    };
    let table = object
        .attribute("Table")
        .map(|table| match object.attribute("Schema") {
            Some(schema) => format!("{schema}.{table}"),
            None => table.to_owned(),
        });
    (table, object.attribute("Index").map(str::to_owned))
}

/// What the common operators do, for the user.
fn explanation(operation: &str) -> Option<&'static str> {
    let text = match operation {
        "Table Scan" => "Reads each row of a table without a clustered index.",
        "Clustered Index Scan" => {
            "Reads each row of the table in the sequence of its clustered index. On a large table, an index on the filter columns can make this faster."
        }
        "Index Scan" => "Reads each entry of a nonclustered index.",
        "Clustered Index Seek" | "Index Seek" => {
            "Finds the rows with an index, for the values of the seek predicate."
        }
        "Key Lookup" | "RID Lookup" => {
            "Reads the other columns of each row from the table. Many lookups are slow; an index with INCLUDE columns can prevent them."
        }
        "Nested Loops" => "Reads the second input once for each row of the first input.",
        "Hash Match" => {
            "Puts one input into a hash table and finds the matches of the other input in it."
        }
        "Merge Join" => "Joins two inputs that have the same sequence.",
        "Sort" => "Sorts the rows. A sort that does not fit in memory spills to tempdb.",
        "Stream Aggregate" | "Hash Aggregate" => "Calculates aggregates, for example count or sum.",
        "Top" => "Stops after the given number of rows.",
        "Filter" => "Removes the rows that do not match the condition.",
        "Compute Scalar" => "Calculates the values of expressions.",
        _ => return None,
    };
    Some(text)
}

/// The total time of an operator and its children, in milliseconds.
fn elapsed(operator: &Element) -> Option<f64> {
    measured(operator).and_then(|values| values.elapsed_ms)
}

fn step(operator: &Element, is_measured: bool, path: &str, hints: &mut Vec<PlanHint>) -> PlanStep {
    let operation = operator
        .attribute("PhysicalOp")
        .unwrap_or("Operator")
        .to_owned();
    let (target, index) = target(operator);
    let mut fields = Vec::new();
    if let Some(logical) = operator
        .attribute("LogicalOp")
        .filter(|logical| *logical != operation)
    {
        fields.push(field("Logical operation", logical, FieldGroup::Step));
    }
    if let Some(index) = index {
        fields.push(field("Index", index, FieldGroup::Step));
    }
    for (element, name) in [
        ("SeekPredicates", "Seek predicate"),
        ("Predicate", "Predicate"),
    ] {
        let mut found = Vec::new();
        operator.own(element, &mut found);
        if let Some(text) = found
            .first()
            .and_then(|element| element.find("ScalarOperator"))
            .and_then(|scalar| scalar.attribute("ScalarString"))
        {
            fields.push(field(name, text, FieldGroup::Step));
        }
    }
    for (attribute, name) in [
        ("EstimateIO", "Estimated I/O cost"),
        ("EstimateCPU", "Estimated CPU cost"),
        ("EstimateExecutions", "Estimated executions"),
        ("EstimatedTotalSubtreeCost", "Cost with the child steps"),
    ] {
        if let Some(value) = operator.attribute(attribute) {
            fields.push(field(name, value, FieldGroup::Estimate));
        }
    }
    let children: Vec<&Element> = operator.child_operators();
    if let Some(warnings) = operator.child("Warnings") {
        for warning in &warnings.children {
            hints.push(PlanHint {
                step: path.to_owned(),
                level: HintLevel::Warning,
                title: format!("Warning: {}", warning.name),
                text: format!(
                    "SQL Server reports the warning {} for this step.",
                    warning.name
                ),
            });
        }
    }
    let own_cost = operator.number("EstimatedTotalSubtreeCost");
    let child_cost: f64 = children
        .iter()
        .filter_map(|child| child.number("EstimatedTotalSubtreeCost"))
        .sum();
    let values = if is_measured {
        measured(operator)
    } else {
        None
    };
    let child_ms: f64 = children.iter().filter_map(|child| elapsed(child)).sum();
    PlanStep {
        explanation: explanation(&operation).map(str::to_owned),
        operation,
        target,
        fields,
        estimated_rows: operator.number("EstimateRows"),
        actual_rows: values.as_ref().map(|values| values.rows),
        loops: values.as_ref().map(|values| values.executions),
        self_cost: own_cost.map(|cost| (cost - child_cost).max(0.0)),
        self_ms: values
            .as_ref()
            .and_then(|values| values.elapsed_ms)
            .map(|total| (total - child_ms).max(0.0)),
        children: children
            .iter()
            .enumerate()
            .map(|(index, child)| step(child, is_measured, &format!("{path}.{index}"), hints))
            .collect(),
    }
}

/// The hints of the missing indexes of a query plan.
fn missing_indexes(plan: &Element, hints: &mut Vec<PlanHint>) {
    let mut groups = Vec::new();
    plan.find_all("MissingIndexGroup", &mut groups);
    for group in groups {
        let impact = group.attribute("Impact").unwrap_or("?");
        let Some(index) = group.child("MissingIndex") else {
            continue;
        };
        let table = format!(
            "{}.{}",
            index.attribute("Schema").unwrap_or_default(),
            index.attribute("Table").unwrap_or_default()
        );
        let columns = |usage: &str| -> Vec<String> {
            index
                .children
                .iter()
                .filter(|column_group| column_group.attribute("Usage") == Some(usage))
                .flat_map(|column_group| column_group.children.iter())
                .filter_map(|column| column.attribute("Name").map(str::to_owned))
                .collect()
        };
        let mut keys = columns("EQUALITY");
        keys.extend(columns("INEQUALITY"));
        let include = columns("INCLUDE");
        let mut statement = format!("CREATE INDEX [name] ON {table} ({})", keys.join(", "));
        if !include.is_empty() {
            statement.push_str(&format!(" INCLUDE ({})", include.join(", ")));
        }
        hints.push(PlanHint {
            step: "0".to_owned(),
            level: HintLevel::Warning,
            title: format!("Missing index on {table}"),
            text: format!(
                "SQL Server estimates that this index makes the statement {impact}% cheaper: {statement}"
            ),
        });
    }
}

/// Converts a showplan into the common form. `None` if the text has no operator.
#[must_use]
pub fn plan(text: &str, is_measured: bool) -> Option<Plan> {
    let document = parse(text)?;
    let mut query_plans = Vec::new();
    document.find_all("QueryPlan", &mut query_plans);
    let mut hints = Vec::new();
    let mut roots = Vec::new();
    for (index, query_plan) in query_plans.iter().enumerate() {
        let path = if query_plans.len() == 1 {
            "0".to_owned()
        } else {
            format!("0.{index}")
        };
        if let Some(operator) = query_plan.child_operators().first() {
            roots.push(step(operator, is_measured, &path, &mut hints));
        }
        missing_indexes(query_plan, &mut hints);
    }
    let root = match roots.len() {
        0 => return None,
        1 => roots.remove(0),
        _ => PlanStep {
            operation: "Batch".to_owned(),
            target: None,
            explanation: None,
            fields: Vec::new(),
            estimated_rows: None,
            actual_rows: None,
            loops: None,
            self_cost: None,
            self_ms: None,
            children: roots,
        },
    };
    let stats = query_plans
        .first()
        .and_then(|plan| plan.child("QueryTimeStats"));
    Some(Plan {
        root,
        is_measured,
        total_ms: if is_measured {
            stats.and_then(|stats| stats.number("ElapsedTime"))
        } else {
            None
        },
        planning_ms: query_plans
            .first()
            .and_then(|plan| plan.number("CompileTime")),
        cost_unit: "cost units".to_owned(),
        totals: stats
            .and_then(|stats| stats.attribute("CpuTime"))
            .map(|cpu| vec![field("CPU time (ms)", cpu, FieldGroup::Measured)])
            .unwrap_or_default(),
        hints,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTUAL: &str = r#"<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan" Version="1.564"><BatchSequence><Batch><Statements><StmtSimple StatementText="SELECT count(*) FROM t WHERE s = N'x'" StatementSubTreeCost="0.5"><QueryPlan CompileTime="2"><MissingIndexes><MissingIndexGroup Impact="93.5"><MissingIndex Database="[shop]" Schema="[dbo]" Table="[t]"><ColumnGroup Usage="EQUALITY"><Column Name="[s]" ColumnId="2"/></ColumnGroup><ColumnGroup Usage="INCLUDE"><Column Name="[d]" ColumnId="3"/></ColumnGroup></MissingIndex></MissingIndexGroup></MissingIndexes><QueryTimeStats CpuTime="3" ElapsedTime="7"/><RelOp NodeId="0" PhysicalOp="Stream Aggregate" LogicalOp="Aggregate" EstimateRows="1" EstimatedTotalSubtreeCost="0.5"><RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="1" ActualExecutions="1" ActualElapsedms="6"/></RunTimeInformation><StreamAggregate><RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="40" EstimatedTotalSubtreeCost="0.4"><RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualRows="30" ActualExecutions="1" ActualElapsedms="4"/><RunTimeCountersPerThread Thread="1" ActualRows="12" ActualExecutions="1" ActualElapsedms="5"/></RunTimeInformation><IndexScan><Object Database="[shop]" Schema="[dbo]" Table="[t]" Index="[PK_t]"/><Predicate><ScalarOperator ScalarString="[shop].[dbo].[t].[s]=N'x'"/></Predicate></IndexScan></RelOp></StreamAggregate></RelOp></QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;

    #[test]
    fn a_measured_showplan_has_steps_times_and_hints() {
        let plan = plan(ACTUAL, true).unwrap();

        assert!(plan.is_measured);
        assert_eq!(plan.total_ms, Some(7.0));
        assert_eq!(plan.planning_ms, Some(2.0));
        let root = &plan.root;
        assert_eq!(root.operation, "Stream Aggregate");
        assert_eq!(root.fields[0].value, "Aggregate");
        assert!((root.self_cost.unwrap() - 0.1).abs() < 1e-9);
        assert_eq!(root.self_ms, Some(1.0));
        let scan = &root.children[0];
        assert_eq!(scan.target.as_deref(), Some("[dbo].[t]"));
        assert_eq!(scan.actual_rows, Some(42.0));
        assert_eq!(scan.loops, Some(2.0));
        assert_eq!(scan.self_ms, Some(5.0));
        assert!(scan.fields.iter().any(|field| field.value == "[PK_t]"));
        assert!(scan.fields.iter().any(|field| field.value.contains("N'x'")));
        assert_eq!(plan.hints.len(), 1);
        assert!(
            plan.hints[0]
                .text
                .contains("CREATE INDEX [name] ON [dbo].[t] ([s]) INCLUDE ([d])")
        );
    }

    #[test]
    fn a_step_without_measured_values_gets_those_of_its_child() {
        let text = r#"<ShowPlanXML><QueryPlan><RelOp PhysicalOp="Compute Scalar" EstimatedTotalSubtreeCost="1"><ComputeScalar><RelOp PhysicalOp="Stream Aggregate" EstimatedTotalSubtreeCost="1"><RunTimeInformation><RunTimeCountersPerThread ActualRows="1" ActualExecutions="1" ActualElapsedms="3"/></RunTimeInformation></RelOp></ComputeScalar></RelOp></QueryPlan></ShowPlanXML>"#;
        let plan = plan(text, true).unwrap();

        assert_eq!(plan.root.actual_rows, Some(1.0));
        assert_eq!(plan.root.self_ms, Some(0.0));
        assert_eq!(plan.root.children[0].self_ms, Some(3.0));
    }

    #[test]
    fn an_estimate_has_no_measured_values() {
        let plan = plan(ACTUAL, false).unwrap();

        assert!(!plan.is_measured);
        assert_eq!(plan.total_ms, None);
        assert_eq!(plan.root.actual_rows, None);
        assert_eq!(plan.root.children[0].estimated_rows, Some(40.0));
        assert!(super::plan("not xml <", false).is_none());
        assert!(super::plan("", false).is_none());
    }
}
