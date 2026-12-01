//! The columns and the values of a SQL Server result, as text.

use tabloxide_core::{Column, ColumnKind, Row};
use tiberius::time::{Date, DateTime, DateTime2, DateTimeOffset, SmallDateTime, Time};
use tiberius::{ColumnData, ColumnType};

/// The type name and the kind of a result column.
fn type_of(kind: ColumnType) -> (&'static str, ColumnKind) {
    use ColumnType::*;
    match kind {
        Bit | Bitn => ("bit", ColumnKind::Boolean),
        Int1 => ("tinyint", ColumnKind::Number),
        Int2 => ("smallint", ColumnKind::Number),
        Int4 | Intn => ("int", ColumnKind::Number),
        Int8 => ("bigint", ColumnKind::Number),
        Float4 => ("real", ColumnKind::Number),
        Float8 | Floatn => ("float", ColumnKind::Number),
        Decimaln | Numericn => ("decimal", ColumnKind::Number),
        Money | Money4 => ("money", ColumnKind::Number),
        Datetime | Datetimen => ("datetime", ColumnKind::Temporal),
        Datetime4 => ("smalldatetime", ColumnKind::Temporal),
        Daten => ("date", ColumnKind::Temporal),
        Timen => ("time", ColumnKind::Temporal),
        Datetime2 => ("datetime2", ColumnKind::Temporal),
        DatetimeOffsetn => ("datetimeoffset", ColumnKind::Temporal),
        Guid => ("uniqueidentifier", ColumnKind::Text),
        BigVarChar => ("varchar", ColumnKind::Text),
        BigChar => ("char", ColumnKind::Text),
        NVarchar => ("nvarchar", ColumnKind::Text),
        NChar => ("nchar", ColumnKind::Text),
        Text => ("text", ColumnKind::Text),
        NText => ("ntext", ColumnKind::Text),
        Xml => ("xml", ColumnKind::Text),
        BigVarBin => ("varbinary", ColumnKind::Other),
        BigBinary => ("binary", ColumnKind::Other),
        Image => ("image", ColumnKind::Other),
        Udt => ("udt", ColumnKind::Other),
        SSVariant => ("sql_variant", ColumnKind::Other),
        Null => ("null", ColumnKind::Other),
    }
}

/// The column of a result.
#[must_use]
pub fn column(column: &tiberius::Column) -> Column {
    let (name, kind) = type_of(column.column_type());
    Column {
        name: column.name().to_owned(),
        type_name: Some(name.to_owned()),
        kind,
    }
}

/// Writes bytes as `0x` and hexadecimal digits.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(2 + bytes.len() * 2);
    text.push_str("0x");
    for byte in bytes {
        text.push_str(&format!("{byte:02X}"));
    }
    text
}

/// The year, the month, and the day of a day number, where day 0 is 1970-01-01.
/// This is the algorithm `civil_from_days` of Howard Hinnant.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = u32::try_from(day_of_year - (153 * month_index + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    })
    .unwrap_or(1);
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The day number of 0001-01-01 and of 1900-01-01, where day 0 is 1970-01-01.
const DAY_OF_YEAR_1: i64 = -719_162;
const DAY_OF_1900: i64 = -25_567;

fn date_text(days_since_1970: i64) -> String {
    let (year, month, day) = civil_from_days(days_since_1970);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A time of the day from units of 10^-`scale` seconds, with `scale` digits after the
/// point.
fn time_text(increments: u64, scale: u8) -> String {
    let unit = 10_u64.pow(u32::from(scale));
    let seconds = increments / unit;
    let fraction = increments % unit;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut text = format!("{hours:02}:{minutes:02}:{seconds:02}");
    if scale > 0 {
        text.push_str(&format!(".{fraction:0width$}", width = usize::from(scale)));
    }
    text
}

fn date(date: Date) -> String {
    date_text(DAY_OF_YEAR_1 + i64::from(date.days()))
}

fn time(time: Time) -> String {
    time_text(time.increments(), time.scale())
}

fn datetime2(value: DateTime2) -> String {
    format!("{} {}", date(value.date()), time(value.time()))
}

/// `datetime` counts 1/300 seconds. Its text has three digits after the point.
fn datetime(value: DateTime) -> String {
    let fragments = u64::from(value.seconds_fragments());
    let millis = (fragments * 10 + 1) / 3;
    format!(
        "{} {}",
        date_text(DAY_OF_1900 + i64::from(value.days())),
        time_text(millis, 3)
    )
}

/// `smalldatetime` counts minutes.
fn small_datetime(value: SmallDateTime) -> String {
    format!(
        "{} {}",
        date_text(DAY_OF_1900 + i64::from(value.days())),
        time_text(u64::from(value.seconds_fragments()) * 60, 0)
    )
}

/// The server sends the time in UTC and the offset. The text has the local time.
fn datetime_offset(value: DateTimeOffset) -> String {
    let utc = value.datetime2();
    let scale = utc.time().scale();
    let unit = 10_i64.pow(u32::from(scale));
    let per_day = 86_400 * unit;
    let offset = i64::from(value.offset());
    let increments = i64::try_from(utc.time().increments()).unwrap_or(0) + offset * 60 * unit;
    let days = i64::from(utc.date().days()) + increments.div_euclid(per_day);
    let local = u64::try_from(increments.rem_euclid(per_day)).unwrap_or(0);
    let sign = if offset < 0 { '-' } else { '+' };
    format!(
        "{} {} {sign}{:02}:{:02}",
        date_text(DAY_OF_YEAR_1 + days),
        time_text(local, scale),
        offset.abs() / 60,
        offset.abs() % 60
    )
}

/// The text of one value. `None` is NULL.
#[must_use]
pub fn cell_text(value: &ColumnData<'_>) -> Option<String> {
    match value {
        ColumnData::U8(value) => value.map(|number| number.to_string()),
        ColumnData::I16(value) => value.map(|number| number.to_string()),
        ColumnData::I32(value) => value.map(|number| number.to_string()),
        ColumnData::I64(value) => value.map(|number| number.to_string()),
        ColumnData::F32(value) => value.map(|number| number.to_string()),
        ColumnData::F64(value) => value.map(|number| number.to_string()),
        ColumnData::Bit(value) => value.map(|flag| if flag { "1" } else { "0" }.to_owned()),
        ColumnData::String(value) => value.as_ref().map(|text| text.to_string()),
        ColumnData::Guid(value) => value.map(|guid| guid.to_string().to_uppercase()),
        ColumnData::Binary(value) => value.as_ref().map(|bytes| hex(bytes)),
        ColumnData::Numeric(value) => value.map(|number| number.to_string()),
        ColumnData::Xml(value) => value.as_ref().map(|xml| xml.to_string()),
        ColumnData::DateTime(value) => value.map(datetime),
        ColumnData::SmallDateTime(value) => value.map(small_datetime),
        ColumnData::Time(value) => value.map(time),
        ColumnData::Date(value) => value.map(date),
        ColumnData::DateTime2(value) => value.map(datetime2),
        ColumnData::DateTimeOffset(value) => value.map(datetime_offset),
    }
}

/// The text of each value of a row.
#[must_use]
pub fn row_text(row: tiberius::Row) -> Row {
    row.into_iter().map(|value| cell_text(&value)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times_have_the_text_of_sql_server() {
        assert_eq!(date(Date::new(738_886)), "2024-01-02");
        assert_eq!(time(Time::new(4_500_050, 2)), "12:30:00.50");
        assert_eq!(
            datetime2(DateTime2::new(Date::new(738_886), Time::new(11_045_123, 3))),
            "2024-01-02 03:04:05.123"
        );
        assert_eq!(
            datetime(DateTime::new(45_291, 3_313_537)),
            "2024-01-02 03:04:05.123"
        );
        assert_eq!(
            small_datetime(SmallDateTime::new(45_291, 184)),
            "2024-01-02 03:04:00"
        );
        let offset = DateTimeOffset::new(
            DateTime2::new(Date::new(738_886), Time::new(38_450_000_000, 7)),
            120,
        );
        assert_eq!(
            datetime_offset(offset),
            "2024-01-02 03:04:05.0000000 +02:00"
        );
        let west = DateTimeOffset::new(DateTime2::new(Date::new(738_886), Time::new(0, 0)), -90);
        assert_eq!(datetime_offset(west), "2024-01-01 22:30:00 -01:30");
    }

    #[test]
    fn other_values_are_text() {
        assert_eq!(
            cell_text(&ColumnData::Bit(Some(true))).as_deref(),
            Some("1")
        );
        assert_eq!(
            cell_text(&ColumnData::Binary(Some(vec![0xDE, 0xAD].into()))).as_deref(),
            Some("0xDEAD")
        );
        assert_eq!(cell_text(&ColumnData::I32(None)), None);
        assert_eq!(
            type_of(ColumnType::NVarchar),
            ("nvarchar", ColumnKind::Text)
        );
        assert_eq!(type_of(ColumnType::Datetime2).1, ColumnKind::Temporal);
    }
}
