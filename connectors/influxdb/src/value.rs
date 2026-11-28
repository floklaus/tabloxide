//! Converts the Arrow data of a result into the columns and the text rows of Tabloxide.

use arrow_array::{Array, RecordBatch};
use arrow_cast::display::{ArrayFormatter, FormatOptions};
use arrow_schema::{ArrowError, DataType, Schema};
use tabloxide_core::{Column, ColumnKind, Row};

/// The general category of an Arrow type. The grid and the charts use it.
#[must_use]
pub fn kind(data_type: &DataType) -> ColumnKind {
    match data_type {
        DataType::Int8
        | DataType::Int16
        | DataType::Int32
        | DataType::Int64
        | DataType::UInt8
        | DataType::UInt16
        | DataType::UInt32
        | DataType::UInt64
        | DataType::Float16
        | DataType::Float32
        | DataType::Float64
        | DataType::Decimal32(..)
        | DataType::Decimal64(..)
        | DataType::Decimal128(..)
        | DataType::Decimal256(..) => ColumnKind::Number,
        DataType::Boolean => ColumnKind::Boolean,
        DataType::Timestamp(..)
        | DataType::Date32
        | DataType::Date64
        | DataType::Time32(_)
        | DataType::Time64(_) => ColumnKind::Temporal,
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => ColumnKind::Text,
        // A tag is a dictionary of texts. The category is that of its values.
        DataType::Dictionary(_, values) => kind(values),
        _ => ColumnKind::Other,
    }
}

/// The columns of a result, with the type names of Arrow.
#[must_use]
pub fn columns(schema: &Schema) -> Vec<Column> {
    schema
        .fields()
        .iter()
        .map(|field| Column {
            name: field.name().clone(),
            type_name: Some(field.data_type().to_string()),
            kind: kind(field.data_type()),
        })
        .collect()
}

/// Converts the rows `start..start + count` of a batch to text. NULL is `None`.
///
/// # Errors
///
/// Returns an error if Arrow cannot write a value as text.
pub fn rows(batch: &RecordBatch, start: usize, count: usize) -> Result<Vec<Row>, ArrowError> {
    // The text of a NULL in a list or a structure. A NULL cell is `None`.
    let options = FormatOptions::default().with_null("NULL");
    let columns = batch
        .columns()
        .iter()
        .map(|array| {
            let formatter = ArrayFormatter::try_new(array.as_ref(), &options)?;
            Ok((formatter, array.logical_nulls()))
        })
        .collect::<Result<Vec<_>, ArrowError>>()?;
    (start..start + count)
        .map(|index| {
            columns
                .iter()
                .map(|(formatter, nulls)| {
                    if nulls.as_ref().is_some_and(|nulls| nulls.is_null(index)) {
                        Ok(None)
                    } else {
                        formatter.value(index).try_to_string().map(Some)
                    }
                })
                .collect()
        })
        .collect()
}

/// Converts all rows of the batches to text. For the small results of the catalog.
///
/// # Errors
///
/// Returns an error if Arrow cannot write a value as text.
pub fn all_rows(batches: &[RecordBatch]) -> Result<Vec<Row>, ArrowError> {
    let mut all = Vec::new();
    for batch in batches {
        all.extend(rows(batch, 0, batch.num_rows())?);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::types::Int32Type;
    use arrow_array::{
        BooleanArray, DictionaryArray, Float64Array, Int64Array, StringArray,
        TimestampNanosecondArray,
    };
    use arrow_schema::{Field, TimeUnit};
    use std::sync::Arc;

    fn batch() -> RecordBatch {
        let room: DictionaryArray<Int32Type> = vec![Some("Kitchen"), None, Some("Kitchen")]
            .into_iter()
            .collect();
        RecordBatch::try_from_iter(vec![
            (
                "time",
                Arc::new(TimestampNanosecondArray::from(vec![
                    1_700_000_000_000_000_000,
                    1_700_000_060_500_000_000,
                    1_700_000_120_000_000_000,
                ])) as Arc<dyn Array>,
            ),
            ("room", Arc::new(room)),
            (
                "temp",
                Arc::new(Float64Array::from(vec![Some(22.5), None, Some(21.0)])),
            ),
            ("co", Arc::new(Int64Array::from(vec![0, 1, 4]))),
            (
                "ok",
                Arc::new(BooleanArray::from(vec![Some(true), Some(false), None])),
            ),
            (
                "note",
                Arc::new(StringArray::from(vec![Some("fine"), Some(""), None])),
            ),
        ])
        .unwrap()
    }

    #[test]
    fn the_columns_have_the_arrow_type_and_the_category() {
        let columns = columns(&batch().schema());

        let summary: Vec<(&str, ColumnKind)> = columns
            .iter()
            .map(|column| (column.name.as_str(), column.kind))
            .collect();
        assert_eq!(
            summary,
            [
                ("time", ColumnKind::Temporal),
                ("room", ColumnKind::Text),
                ("temp", ColumnKind::Number),
                ("co", ColumnKind::Number),
                ("ok", ColumnKind::Boolean),
                ("note", ColumnKind::Text),
            ]
        );
        assert!(
            columns[0]
                .type_name
                .as_deref()
                .unwrap()
                .starts_with("Timestamp")
        );
    }

    #[test]
    fn the_rows_are_text_and_null_is_none() {
        let rows = rows(&batch(), 0, 3).unwrap();

        assert_eq!(
            rows[0],
            [
                Some("2023-11-14T22:13:20".to_owned()),
                Some("Kitchen".to_owned()),
                Some("22.5".to_owned()),
                Some("0".to_owned()),
                Some("true".to_owned()),
                Some("fine".to_owned()),
            ]
        );
        // A NULL tag, a NULL field, and an empty text are different values.
        assert_eq!(rows[1][1], None);
        assert_eq!(rows[1][2], None);
        assert_eq!(rows[1][5], Some(String::new()));
        assert_eq!(rows[1][0].as_deref(), Some("2023-11-14T22:14:20.500"));
        assert_eq!(rows[2][4], None);
        assert_eq!(rows[2][5], None);
    }

    #[test]
    fn a_part_of_a_batch_gives_only_its_rows() {
        let rows = rows(&batch(), 1, 2).unwrap();

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][3].as_deref(), Some("4"));
    }

    #[test]
    fn a_null_in_a_list_is_the_word_null_and_a_null_cell_is_none() {
        use arrow_array::ListArray;
        use arrow_array::types::Int64Type;
        let lists = ListArray::from_iter_primitive::<Int64Type, _, _>(vec![
            Some(vec![Some(1), None, Some(3)]),
            None,
        ]);
        let batch = RecordBatch::try_from_iter(vec![("values", Arc::new(lists) as Arc<dyn Array>)])
            .unwrap();

        let rows = rows(&batch, 0, 2).unwrap();

        assert_eq!(rows[0][0].as_deref(), Some("[1, NULL, 3]"));
        assert_eq!(rows[1][0], None);
    }

    #[test]
    fn a_type_without_a_category_is_other() {
        let list = DataType::List(Arc::new(Field::new("item", DataType::Int64, true)));
        let with_zone = DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()));

        assert_eq!(kind(&list), ColumnKind::Other);
        assert_eq!(kind(&with_zone), ColumnKind::Temporal);
        assert_eq!(kind(&DataType::Null), ColumnKind::Other);
    }
}
