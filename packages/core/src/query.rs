// Filters and ordering over records, as plain data. Pure: db.rs walks a collection's records and
// asks these which match and how they sort. There are no indexes; at app scale a scan is cheap.
//
// A query can be written as JSON:
//
//   { "where": { "listID": "inbox", "due": { "gte": "2026-11-01", "lt": "2026-12-01" } },
//     "orderBy": [{ "field": "priority", "direction": "desc" }, { "field": "createdAt" }],
//     "offset": 50,
//     "limit": 25 }
//
// In `where`, a field maps to the value it must equal, or to an object of tests it must pass: ranges
// (`lt`, `lte`, `gt`, `gte`), `not` a value, `in` a list of values, and for strings `startsWith`,
// `endsWith` and `includes`.
// A field holding an array can be asked whether it `contains` a value; that is all an array answers.
// Every condition in one object must hold; an array of objects matches records meeting any one of
// them. Anything else is refused rather than read as matching more than was asked.
//
// `orderBy` is one `{ "field": …, "direction": … }` or an array of them: the first sorts the
// records, and each later one those the ones before it leave equal.
use std::cmp::Ordering;

use serde_json::Value as Json;

use crate::{Error, Result};

/// A value that can be compared and sorted. Different types never equal each other, and sort in
/// this order: null, false, true, numbers, strings (as UTF-8 bytes, not by locale).
#[derive(Clone, Debug)]
pub enum Scalar {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
}

impl Scalar {
    /// `None` for an array or an object.
    pub fn of(value: &Json) -> Option<Scalar> {
        match value {
            Json::Null => Some(Scalar::Null),
            Json::Bool(value) => Some(Scalar::Bool(*value)),
            Json::Number(value) => value.as_f64().map(Scalar::Number),
            Json::String(value) => Some(Scalar::Text(value.clone())),
            Json::Array(_) | Json::Object(_) => None,
        }
    }

    /// Reads a scalar from JSON text; `None` for an array or an object, which it does not parse.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    /// The field holds a single value other than this one. A record without the field does not match.
    Ne,
    /// Matched by bytes, so by case. Only strings match.
    StartsWith,
    /// As `StartsWith`, at the string's end.
    EndsWith,
    /// As `StartsWith`, anywhere in the string.
    Includes,
    Lt,
    Lte,
    Gt,
    Gte,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    Compare {
        field: String,
        op: Op,
        value: Scalar,
    },
    /// The field holds an array with `value` among its elements. A field holding the value itself
    /// does not match, nor does an array holding it deeper down.
    Contains {
        field: String,
        value: Scalar,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Asc,
    Desc,
}

/// One field to sort by, in `direction`. A query sorts by each of its `order_by` in turn, then by
/// record ID in the last one's direction. Records without a single value in any of the fields,
/// missing it or holding an array or object, are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderBy {
    pub field: String,
    pub direction: Direction,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// The records to read; every live record of the collection when `None`.
    pub filter: Option<Filter>,
    /// The fields to sort by, the first deciding most. Record-ID order when empty.
    pub order_by: Vec<OrderBy>,
    /// How many of the matches to pass over, in the query's order, before the first one returned.
    pub offset: usize,
    pub limit: Option<usize>,
}

fn invalid<T>(message: String) -> Result<T> {
    Err(Error::Invalid(message))
}

impl Filter {
    /// Reads a `where`: one object whose conditions all hold, or an array of them of which any one
    /// does. An object's `any` or `all`, holding an array of `where`s, nests them.
    pub fn parse(json: &Json) -> Result<Filter> {
        let Json::Array(alternatives) = json else {
            return parse_conditions(json);
        };
        let mut filters = alternatives.iter().map(parse_conditions).collect::<Result<Vec<_>>>()?;
        match filters.len() {
            0 => invalid("query where must not be an empty array".into()),
            1 => Ok(filters.remove(0)),
            _ => Ok(Filter::Any(filters)),
        }
    }

    /// Whether a record matches. `json` returns the JSON text of one of the record's fields, or
    /// `None` if the record lacks it, so only the fields the filter names are read. A missing field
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
}

fn parse_conditions(json: &Json) -> Result<Filter> {
    let Json::Object(fields) = json else {
        return invalid("query where must be an object or an array of objects".into());
    };
    let mut conditions = Vec::new();
    for (field, condition) in fields {
        // `any` or `all` holding an array joins a `where` per element. No field's condition is an
        // array, so a field named `any` or `all` can still be tested with a scalar or operators.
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
                "contains" => {
                    let Some(value) = Scalar::of(bound) else {
                        return invalid(format!("query contains on {field:?} requires a scalar"));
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
                    // An empty list matches nothing, as a list built at run time may be.
                    conditions.push(Filter::Any(values.into_iter().map(|value| compare(Op::Eq, value)).collect()));
                    continue;
                }
                _ => return invalid(format!("unknown query operator {operator:?} on {field:?}")),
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

impl Query {
    /// Reads `{ "where": …, "orderBy": { "field": …, "direction": "asc" | "desc" }, "offset": …, "limit": … }`,
    /// each optional. `orderBy` can also be an array of such orders.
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

/// The values a record sorts by, one for each order, or `None` if the record lacks a single value
/// in any of their fields. `json` is as for `Filter::matches`.
pub fn sort_values<'a>(orders: &[OrderBy], json: &dyn Fn(&str) -> Option<&'a str>) -> Option<Vec<Scalar>> {
    orders.iter().map(|order| json(&order.field).and_then(Scalar::parse)).collect()
}

/// How two records' `sort_values` compare, each value in its order's direction.
pub fn compare_sort_values(orders: &[OrderBy], a: &[Scalar], b: &[Scalar]) -> Ordering {
    let pairs = orders.iter().zip(a.iter().zip(b));
    pairs.fold(Ordering::Equal, |so_far, (order, (a, b))| {
        so_far.then_with(|| order.direction.apply(a.cmp(b)))
    })
}

impl Direction {
    /// An ascending comparison, turned around when descending.
    pub fn apply(self, order: Ordering) -> Ordering {
        match self {
            Direction::Asc => order,
            Direction::Desc => order.reverse(),
        }
    }
}

fn parse_order(json: &Json) -> Result<OrderBy> {
    let bad = || invalid("query orderBy must name a field and a direction of asc or desc, or be an array of such".into());
    let Json::Object(order) = json else { return bad() };
    let Some(Json::String(field)) = order.get("field") else {
        return bad();
    };
    let direction = match order.get("direction") {
        None => Direction::Asc,
        Some(Json::String(direction)) if direction == "asc" => Direction::Asc,
        Some(Json::String(direction)) if direction == "desc" => Direction::Desc,
        Some(_) => return bad(),
    };
    if order.keys().any(|key| key != "field" && key != "direction") {
        return bad();
    }
    Ok(OrderBy {
        field: field.clone(),
        direction,
    })
}
