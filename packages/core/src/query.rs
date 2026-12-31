// Filters and ordering over records, as plain data. db.rs applies them as it scans a collection.
// The JSON form is documented in apps/docs (typescript/records.md). The parser refuses anything it
// does not understand, rather than read it as matching more than was asked.
use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde_json::Value as Json;
use serde_json::value::RawValue;

use crate::{Error, Result};

/// A value that can be compared and sorted. Values of different types are never equal. They sort in
/// this order: null, false, true, numbers, strings (as UTF-8 bytes, not by locale).
#[derive(Clone, Debug)]
pub enum Scalar {
    /// JSON `null`. A missing field compares as null too.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number.
    Number(f64),
    /// A string.
    Text(String),
}

impl Scalar {
    /// Converts a JSON value. `None` for an array or an object.
    pub fn of(value: &Json) -> Option<Scalar> {
        match value {
            Json::Null => Some(Scalar::Null),
            Json::Bool(value) => Some(Scalar::Bool(*value)),
            Json::Number(value) => value.as_f64().map(Scalar::Number),
            Json::String(value) => Some(Scalar::Text(value.clone())),
            Json::Array(_) | Json::Object(_) => None,
        }
    }

    /// Parses JSON text. `None` for an array or an object, which it does not parse.
    pub fn parse(json: &str) -> Option<Scalar> {
        if json.starts_with(['[', '{']) {
            return None;
        }
        Scalar::of(&serde_json::from_str(json).ok()?)
    }

    fn rank(&self) -> u8 {
        match self {
            Scalar::Null => 0,
            Scalar::Bool(_) => 1,
            Scalar::Number(_) => 2,
            Scalar::Text(_) => 3,
        }
    }
}

impl Ord for Scalar {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Scalar::Bool(a), Scalar::Bool(b)) => a.cmp(b),
            // Adding zero turns -0.0 into 0.0, which `total_cmp` would otherwise tell apart.
            (Scalar::Number(a), Scalar::Number(b)) => (a + 0.0).total_cmp(&(b + 0.0)),
            (Scalar::Text(a), Scalar::Text(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

impl PartialOrd for Scalar {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Scalar {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Scalar {}

/// How a filter compares a field with a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// The field equals the value.
    Eq,
    /// The field holds a single value other than this one. A record without the field does not match.
    Ne,
    /// This op and the next two match only strings. They compare bytes, so they are case-sensitive.
    StartsWith,
    /// The field is a string that ends with the value.
    EndsWith,
    /// The field is a string that contains the value.
    Includes,
    /// The field is less than the value.
    Lt,
    /// The field is less than or equal to the value.
    Lte,
    /// The field is greater than the value.
    Gt,
    /// The field is greater than or equal to the value.
    Gte,
}

/// Which records a query keeps.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// Every filter inside matches. An empty list matches every record.
    All(Vec<Filter>),
    /// At least one filter inside matches.
    Any(Vec<Filter>),
    /// A field compares with a value as `op` says.
    Compare {
        /// The field to compare.
        field: String,
        /// How to compare.
        op: Op,
        /// The value to compare with.
        value: Scalar,
    },
    /// The field holds an array with `value` among its elements. A field that holds the value itself
    /// does not match. Nor does an array that holds it deeper down.
    Contains {
        /// The list field to look in.
        field: String,
        /// The value to look for.
        value: Scalar,
    },
    /// The field holds an object that matches `filter`. An array of such objects does not match.
    Object {
        /// The object field to look in.
        field: String,
        /// What the object must match.
        filter: Box<Filter>,
    },
    /// The field holds an array with an object among its elements that matches `filter`. One object
    /// must match all of it.
    ContainsObject {
        /// The list field to look in.
        field: String,
        /// What the object must match.
        filter: Box<Filter>,
    },
}

/// Which way a sort runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Smallest first.
    Asc,
    /// Largest first.
    Desc,
}

/// A query sorts by each of its `order_by` in turn, then by record ID in the last one's direction.
/// It leaves out records without a single value (missing, an array or an object) in any of the
/// fields.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderBy {
    /// The field to sort by.
    pub field: String,
    /// Which way to sort.
    pub direction: Direction,
}

/// What to read from a collection: which records, in what order, and how many.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// The records to read. `None` reads every live record of the collection.
    pub filter: Option<Filter>,
    /// When empty, records come in record-ID order.
    pub order_by: Vec<OrderBy>,
    /// How many matching records to skip.
    pub offset: usize,
    /// The most records to give. `None` gives them all.
    pub limit: Option<usize>,
}

fn invalid<T>(message: String) -> Result<T> {
    Err(Error::Invalid(message))
}

impl Filter {
    /// Reads a filter from its JSON form.
    ///
    /// Fails with [`Error::Invalid`] when the JSON is not a filter.
    pub fn parse(json: &Json) -> Result<Filter> {
        let Json::Object(fields) = json else {
            return invalid("query where must be an object".into());
        };
        let mut conditions = Vec::new();
        for (field, condition) in fields {
            // `any` or `all` with an array value joins one `where` per element. No field's condition is
            // an array. So a field named `any` or `all` can still be tested with a scalar or operators.
            if let Json::Array(wheres) = condition
                && (field == "any" || field == "all")
            {
                if wheres.is_empty() {
                    return invalid(format!("query {field} must not be an empty array"));
                }
                let filters = wheres.iter().map(Filter::parse).collect::<Result<Vec<_>>>()?;
                conditions.push(if field == "any" {
                    Filter::Any(filters)
                } else {
                    Filter::All(filters)
                });
                continue;
            }
            if let Some(value) = Scalar::of(condition) {
                conditions.push(Filter::Compare {
                    field: field.clone(),
                    op: Op::Eq,
                    value,
                });
                continue;
            }
            let Json::Object(operators) = condition else {
                return invalid(format!("query condition on {field:?} must be a scalar or an object of operators"));
            };
            if operators.is_empty() {
                return invalid(format!("query condition on {field:?} must name an operator"));
            }
            for (operator, bound) in operators {
                let compare = |op, value| Filter::Compare {
                    field: field.clone(),
                    op,
                    value,
                };
                let op = match operator.as_str() {
                    "lt" => Op::Lt,
                    "lte" => Op::Lte,
                    "gt" => Op::Gt,
                    "gte" => Op::Gte,
                    "not" => Op::Ne,
                    "startsWith" => Op::StartsWith,
                    "endsWith" => Op::EndsWith,
                    "includes" => Op::Includes,
                    "where" => {
                        let filter = Box::new(Filter::parse(bound)?);
                        let field = field.clone();
                        conditions.push(Filter::Object { field, filter });
                        continue;
                    }
                    "contains" if bound.is_object() => {
                        let filter = Box::new(Filter::parse(bound)?);
                        let field = field.clone();
                        conditions.push(Filter::ContainsObject { field, filter });
                        continue;
                    }
                    "contains" => {
                        let Some(value) = Scalar::of(bound) else {
                            return invalid(format!("query contains on {field:?} requires a scalar or a where"));
                        };
                        let field = field.clone();
                        conditions.push(Filter::Contains { field, value });
                        continue;
                    }
                    "in" => {
                        let values = bound
                            .as_array()
                            .and_then(|values| values.iter().map(Scalar::of).collect::<Option<Vec<_>>>());
                        let Some(values) = values else {
                            return invalid(format!("query in on {field:?} requires an array of scalars"));
                        };
                        // An empty list is allowed, because a list built at run time may be empty. It
                        // matches nothing.
                        conditions.push(Filter::Any(values.into_iter().map(|value| compare(Op::Eq, value)).collect()));
                        continue;
                    }
                    _ => {
                        return invalid(format!(
                            "unknown query operator {operator:?} on {field:?} (to test a field inside an object, use where)"
                        ));
                    }
                };
                let value = match (op, Scalar::of(bound)) {
                    (Op::Ne, Some(value)) => value,
                    (Op::Ne, None) => return invalid(format!("query not on {field:?} requires a scalar")),
                    (Op::StartsWith | Op::EndsWith | Op::Includes, Some(value @ Scalar::Text(_))) => value,
                    (Op::StartsWith | Op::EndsWith | Op::Includes, _) => {
                        return invalid(format!("query {operator} on {field:?} requires a string"));
                    }
                    (_, Some(value @ (Scalar::Number(_) | Scalar::Text(_)))) => value,
                    _ => return invalid(format!("query range on {field:?} requires a string or a number")),
                };
                conditions.push(compare(op, value));
            }
        }
        match conditions.len() {
            0 => invalid("query where must hold a condition".into()),
            1 => Ok(conditions.remove(0)),
            _ => Ok(Filter::All(conditions)),
        }
    }

    /// Whether a record matches. `json` returns the JSON text of one of the record's fields, or
    /// `None` if the record lacks it. So only the fields the filter names are read. A missing field
    /// never matches, even for `Ne`. Null is a value, not a missing field. Ranges match only values
    /// of the bound's own type. A comparison never matches an array or an object.
    pub fn matches<'a>(&self, json: &dyn Fn(&str) -> Option<&'a str>) -> bool {
        match self {
            Filter::All(filters) => filters.iter().all(|filter| filter.matches(json)),
            Filter::Any(filters) => filters.iter().any(|filter| filter.matches(json)),
            Filter::Contains { field, value } => {
                let elements = json(field).filter(|text| text.starts_with('['));
                let Some(Ok(elements)) = elements.map(serde_json::from_str::<Vec<Json>>) else {
                    return false;
                };
                elements.iter().any(|element| Scalar::of(element).as_ref() == Some(value))
            }
            Filter::Object { field, filter } => json(field).is_some_and(|text| filter.matches_object(text)),
            Filter::ContainsObject { field, filter } => {
                let elements = json(field).map(serde_json::from_str::<Vec<&RawValue>>);
                let Some(Ok(elements)) = elements else { return false };
                elements.iter().any(|element| filter.matches_object(element.get()))
            }
            Filter::Compare { field, op, value: bound } => {
                let Some(value) = json(field).and_then(Scalar::parse) else {
                    return false;
                };
                let order = value.cmp(bound);
                match op {
                    Op::Eq => order == Ordering::Equal,
                    Op::Ne => order != Ordering::Equal,
                    Op::StartsWith | Op::EndsWith | Op::Includes => match (&value, bound) {
                        (Scalar::Text(value), Scalar::Text(part)) => match op {
                            Op::StartsWith => value.starts_with(part.as_str()),
                            Op::EndsWith => value.ends_with(part.as_str()),
                            _ => value.contains(part.as_str()),
                        },
                        _ => false,
                    },
                    _ if value.rank() != bound.rank() => false,
                    Op::Lt => order == Ordering::Less,
                    Op::Lte => order != Ordering::Greater,
                    Op::Gt => order == Ordering::Greater,
                    Op::Gte => order != Ordering::Less,
                }
            }
        }
    }

    /// Whether `text` is the JSON of an object whose fields match.
    fn matches_object(&self, text: &str) -> bool {
        serde_json::from_str::<BTreeMap<String, &RawValue>>(text)
            .is_ok_and(|fields| self.matches(&|name| fields.get(name).map(|value| value.get())))
    }
}

impl Query {
    /// Reads a query from its JSON form: `where`, `orderBy`, `offset` and `limit`.
    ///
    /// Fails with [`Error::Invalid`] when the JSON is not a query.
    pub fn parse(json: &Json) -> Result<Query> {
        let Json::Object(options) = json else {
            return invalid("query options must be an object".into());
        };
        let mut query = Query::default();
        for (name, option) in options {
            match name.as_str() {
                "where" => query.filter = Some(Filter::parse(option)?),
                "orderBy" => query.order_by = parse_orders(option)?,
                "offset" => match option.as_u64() {
                    Some(offset) => query.offset = offset as usize,
                    None => return invalid("query offset must be a whole number, zero or more".into()),
                },
                "limit" => match option.as_u64() {
                    Some(limit) if limit > 0 => query.limit = Some(limit as usize),
                    _ => return invalid("query limit must be a positive integer".into()),
                },
                _ => return invalid(format!("unknown query option {name:?}")),
            }
        }
        Ok(query)
    }
}

fn parse_orders(json: &Json) -> Result<Vec<OrderBy>> {
    let Json::Array(orders) = json else {
        return Ok(vec![parse_order(json)?]);
    };
    if orders.is_empty() {
        return invalid("query orderBy must not be an empty array".into());
    }
    orders.iter().map(parse_order).collect()
}

/// Returns the values a record sorts by, one for each order. `None` if the record lacks a single
/// value in any of their fields. `json` is as for `Filter::matches`.
pub fn sort_values<'a>(orders: &[OrderBy], json: &dyn Fn(&str) -> Option<&'a str>) -> Option<Vec<Scalar>> {
    orders.iter().map(|order| json(&order.field).and_then(Scalar::parse)).collect()
}

/// Compares two records by their sort values, one value for each order.
pub fn compare_sort_values(orders: &[OrderBy], a: &[Scalar], b: &[Scalar]) -> Ordering {
    let pairs = orders.iter().zip(a.iter().zip(b));
    pairs.fold(Ordering::Equal, |so_far, (order, (a, b))| {
        so_far.then_with(|| order.direction.apply(a.cmp(b)))
    })
}

impl Direction {
    /// Turns an ascending comparison into this direction.
    pub fn apply(self, order: Ordering) -> Ordering {
        match self {
            Direction::Asc => order,
            Direction::Desc => order.reverse(),
        }
    }
}

fn parse_order(json: &Json) -> Result<OrderBy> {
    let bad = || invalid("query orderBy must map one field to asc or desc, or be an array of such".into());
    let Json::Object(order) = json else { return bad() };
    let mut fields = order.iter();
    let (Some((field, Json::String(direction))), None) = (fields.next(), fields.next()) else {
        return bad();
    };
    let direction = match direction.as_str() {
        "asc" => Direction::Asc,
        "desc" => Direction::Desc,
        _ => return bad(),
    };
    Ok(OrderBy {
        field: field.clone(),
        direction,
    })
}
