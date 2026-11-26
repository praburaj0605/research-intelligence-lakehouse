//! Arrow → Iceberg (format v2) type mapping for bronze data.
//!
//! Bronze keeps whatever types the uploaded file had. Iceberg v2 has a smaller
//! type system, so each column is mapped to the closest type that loses no
//! values, and anything without an Iceberg equivalent (nested values,
//! intervals, unions) is rendered as text.

use crate::{LakeError, LakeResult};
use arrow::array::new_null_array;
use arrow::array::{ArrayRef, RecordBatch, StringBuilder};
use arrow::compute::{CastOptions, cast_with_options};
use arrow::datatypes::{DataType, Field, Schema, SchemaRef, TimeUnit};
use arrow::util::display::{ArrayFormatter, FormatOptions};
use std::sync::Arc;

const UTC: &str = "+00:00";

/// The Iceberg-compatible type for a bronze column, or `None` to store it as text.
pub fn compatible_type(dt: &DataType) -> Option<DataType> {
    use DataType::*;
    Some(match dt {
        Boolean | Int32 | Int64 | Float32 | Float64 | Utf8 | Binary | Date32 => dt.clone(),
        Int8 | Int16 | UInt8 | UInt16 => Int32,
        UInt32 => Int64,
        // Full u64 range without loss.
        UInt64 => Decimal128(20, 0),
        Float16 => Float32,
        LargeUtf8 | Utf8View => Utf8,
        LargeBinary | BinaryView | FixedSizeBinary(_) => Binary,
        Date64 => Date32,
        Decimal32(p, s) | Decimal64(p, s) | Decimal128(p, s) if *p <= 38 => Decimal128(*p, *s),
        // Iceberg v2 timestamps are microseconds; zoned values are stored in UTC.
        Timestamp(_, None) => Timestamp(TimeUnit::Microsecond, None),
        Timestamp(_, Some(_)) => Timestamp(TimeUnit::Microsecond, Some(UTC.into())),
        Time32(_) | Time64(_) => Time64(TimeUnit::Microsecond),
        Duration(_) => Int64,
        Null => Utf8,
        Dictionary(_, value) => return compatible_type(value),
        _ => return None,
    })
}

/// The schema the Iceberg table is created from.
pub fn compatible_schema(source: &Schema) -> LakeResult<Schema> {
    if source.fields().is_empty() {
        return Err(LakeError::Invalid("the file has no columns".into()));
    }
    let fields: Vec<Field> = source
        .fields()
        .iter()
        .map(|f| {
            Field::new(
                f.name(),
                compatible_type(f.data_type()).unwrap_or(DataType::Utf8),
                true,
            )
        })
        .collect();
    Ok(Schema::new(fields))
}

/// Convert a bronze batch to the table's Arrow schema (positional: the table
/// was created from [`compatible_schema`] of the same file).
pub fn conform(batch: &RecordBatch, target: &SchemaRef) -> LakeResult<RecordBatch> {
    if batch.num_columns() != target.fields().len() {
        return Err(LakeError::Invalid(format!(
            "the file has {} columns but the table has {}",
            batch.num_columns(),
            target.fields().len()
        )));
    }
    let columns = batch
        .columns()
        .iter()
        .zip(target.fields())
        .map(|(col, field)| convert(col, field))
        .collect::<LakeResult<Vec<_>>>()?;
    RecordBatch::try_new(target.clone(), columns)
        .map_err(|e| LakeError::Invalid(format!("could not build the table batch: {e}")))
}

/// Convert a batch to the table's Arrow schema by column name (appends,
/// US-6.7): table columns the file lacks are NULL; every file column must
/// exist in the table (the caller evolves the schema first).
pub fn conform_by_name(batch: &RecordBatch, target: &SchemaRef) -> LakeResult<RecordBatch> {
    let src = batch.schema();
    for f in src.fields() {
        if target.field_with_name(f.name()).is_err() {
            return Err(LakeError::Invalid(format!(
                "column {:?} is not in the table",
                f.name()
            )));
        }
    }
    let columns = target
        .fields()
        .iter()
        .map(|field| match src.index_of(field.name()) {
            Ok(i) => convert(batch.column(i), field),
            Err(_) => Ok(new_null_array(field.data_type(), batch.num_rows())),
        })
        .collect::<LakeResult<Vec<_>>>()?;
    RecordBatch::try_new(target.clone(), columns)
        .map_err(|e| LakeError::Invalid(format!("could not build the table batch: {e}")))
}

fn convert(col: &ArrayRef, field: &Field) -> LakeResult<ArrayRef> {
    if compatible_type(col.data_type()).is_none() {
        return to_text(col, field.name());
    }
    if col.data_type() == field.data_type() {
        return Ok(col.clone());
    }
    // Strict: a value that does not fit the column fails the write instead of
    // silently becoming NULL.
    let strict = CastOptions {
        safe: false,
        ..Default::default()
    };
    cast_with_options(col, field.data_type(), &strict).map_err(|e| {
        LakeError::Invalid(format!(
            "column {:?} ({}) could not be converted to {}: {e}",
            field.name(),
            col.data_type(),
            field.data_type()
        ))
    })
}

/// Render any Arrow array as text, keeping nulls.
fn to_text(col: &ArrayRef, name: &str) -> LakeResult<ArrayRef> {
    let opts = FormatOptions::default();
    let fmt = ArrayFormatter::try_new(col.as_ref(), &opts).map_err(|e| {
        LakeError::Invalid(format!(
            "column {name:?} could not be rendered as text: {e}"
        ))
    })?;
    let mut out = StringBuilder::with_capacity(col.len(), col.len() * 16);
    for i in 0..col.len() {
        if col.is_null(i) {
            out.append_null();
        } else {
            out.append_value(fmt.value(i).to_string());
        }
    }
    Ok(Arc::new(out.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mapped_type_is_accepted_by_iceberg() {
        use DataType::*;
        let inputs = [
            Boolean,
            Int8,
            Int16,
            Int32,
            Int64,
            UInt8,
            UInt16,
            UInt32,
            UInt64,
            Float16,
            Float32,
            Float64,
            Utf8,
            LargeUtf8,
            Utf8View,
            Binary,
            LargeBinary,
            FixedSizeBinary(4),
            Date32,
            Date64,
            Decimal128(10, 2),
            Timestamp(TimeUnit::Nanosecond, None),
            Timestamp(TimeUnit::Second, Some("Asia/Kolkata".into())),
            Time32(TimeUnit::Millisecond),
            Duration(TimeUnit::Second),
            Null,
            Dictionary(Box::new(Int32), Box::new(Utf8)),
            List(Arc::new(Field::new("item", Int64, true))),
        ];
        let fields: Vec<Field> = inputs
            .iter()
            .enumerate()
            .map(|(i, t)| Field::new(format!("c{i}"), t.clone(), true))
            .collect();
        let schema = compatible_schema(&Schema::new(fields)).expect("mapped");
        iceberg::arrow::arrow_schema_to_schema_auto_assign_ids(&schema)
            .expect("iceberg accepts every mapped type");
    }
}
