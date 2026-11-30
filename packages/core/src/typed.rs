// The same reads, writes and queries as db.rs, checked by the compiler against a record type.
// A layer over `Tx` and nothing more: it builds the untyped `Filter` and `Query`, and turns records
// to and from a struct with serde.
//
//   #[derive(Serialize, Deserialize, Collection)]
//   #[collection("todos")]
//   struct Todo { title: String, done: bool, due: Option<String> }
//
//   todo.insert(&mut tx, "t1")?;
//   Todo::update(&mut tx, "t1", [Todo::done().set(true)])?;
//   let open: Vec<(String, Todo)> = Todo::select()
//       .filter(Todo::done().eq(false).and(Todo::due().lt("2026-12-01")))
//       .order_by(Todo::due().desc())
//       .then_by(Todo::title().asc())
//       .run(&mut tx)?;
//
// The derive (the `derive` crate) names the collection and writes one function per field, so a
// field's name and type in a query are the struct's own.
//
// The struct does not constrain stored records. A record merged from a copy running other code
// may not fit it. A read that meets such a record fails rather than leaving it out.
use std::collections::BTreeMap;
use std::marker::PhantomData;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use crate::db::Tx;
use crate::query::{Direction, Filter, Op, OrderBy, Query, Scalar};
use crate::{Error, Result};

/// Names a struct's collection and gives it a function per field; see the top of this file.
pub use starlingdb_derive::Collection;

/// The field of `T` called `name` in its stored form, holding a `V`.
///
/// What a field can be asked depends on `V`:
///
/// ```
/// # use starlingdb::typed::{Field, Where};
/// # struct Todo;
/// # const DONE: Field<Todo, bool> = Field::new("done");
/// # const DUE: Field<Todo, Option<String>> = Field::new("due");
/// let _: Where<Todo> = DONE.eq(false).and(DUE.lt("2026-12-01"));
/// ```
///
/// A value of another type is refused:
///
/// ```compile_fail
/// # use starlingdb::typed::{Field, Where};
/// # struct Todo;
/// # const DONE: Field<Todo, bool> = Field::new("done");
/// let _: Where<Todo> = DONE.eq("yes");
/// ```
///
/// So is a range on a field without an order:
///
/// ```compile_fail
/// # use starlingdb::typed::{Field, Where};
/// # struct Todo;
/// # const DONE: Field<Todo, bool> = Field::new("done");
/// let _: Where<Todo> = DONE.gt(false);
/// ```
///
/// And comparing a field that holds an array or an object, or a filter on another record type:
///
/// ```compile_fail
/// # use starlingdb::typed::{Field, Where};
/// # struct Todo;
/// # const TAGS: Field<Todo, Vec<String>> = Field::new("tags");
/// let _: Where<Todo> = TAGS.eq("home");
/// ```
///
/// ```compile_fail
/// # use starlingdb::typed::{Field, Where};
/// # struct Todo;
/// # struct List;
/// # const DONE: Field<Todo, bool> = Field::new("done");
/// let _: Where<List> = DONE.eq(false);
/// ```
pub struct Field<T, V> {
    pub name: &'static str,
    types: PhantomData<fn() -> (T, V)>,
}

/// A filter on `T`s.
pub struct Where<T> {
    filter: Filter,
    record: PhantomData<fn() -> T>,
}

/// An ordering of `T`s.
pub struct Order<T> {
    order_by: OrderBy,
    record: PhantomData<fn() -> T>,
}

/// One field of a `T` and the value an update gives it.
pub struct Set<T> {
    name: &'static str,
    /// An error for a value JSON cannot hold, which the update then fails with.
    value: serde_json::Result<Json>,
    record: PhantomData<fn() -> T>,
}

/// A query for `T`s, built by `Collection::select`.
pub struct Select<T> {
    query: Query,
    record: PhantomData<fn() -> T>,
}

/// A field type a query can compare and sort by. `Value` is what it is compared with: itself, or
/// for an `Option`, what the option holds.
pub trait Compared {
    type Value: Into<Scalar>;
}

/// A compared value that has an order, so can bound a range: a number or a string.
pub trait Ranged {}

impl From<bool> for Scalar {
    fn from(value: bool) -> Scalar {
        Scalar::Bool(value)
    }
}

impl From<String> for Scalar {
    fn from(value: String) -> Scalar {
        Scalar::Text(value)
    }
}

impl Compared for bool {
    type Value = bool;
}

impl Compared for String {
    type Value = String;
}

impl Ranged for String {}

impl<V: Compared> Compared for Option<V> {
    type Value = V::Value;
}

// Every number is compared as an f64, as stored numbers are (query.rs), so an i64 or u64 past
// 2^53 is compared rounded.
macro_rules! compared_number {
    ($($number:ty),*) => {$(
        impl From<$number> for Scalar {
            fn from(value: $number) -> Scalar {
                Scalar::Number(value as f64)
            }
        }
        impl Compared for $number {
            type Value = $number;
        }
        impl Ranged for $number {}
    )*};
}
compared_number!(i32, i64, u32, u64, f64);

impl<T, V> Field<T, V> {
    pub const fn new(name: &'static str) -> Field<T, V> {
        Field { name, types: PhantomData }
    }

    /// For `Collection::update`.
    pub fn set(&self, value: impl Into<V>) -> Set<T>
    where
        V: Serialize,
    {
        Set {
            name: self.name,
            value: serde_json::to_value(value.into()),
            record: PhantomData,
        }
    }
}

impl<T, V: Compared> Field<T, V> {
    fn compare(&self, op: Op, value: impl Into<V::Value>) -> Where<T> {
        let filter = Filter::Compare {
            field: self.name.into(),
            op,
            value: value.into().into(),
        };
        Where::new(filter)
    }

    pub fn eq(&self, value: impl Into<V::Value>) -> Where<T> {
        self.compare(Op::Eq, value)
    }

    /// Matches records holding another value in the field; a record without the field does not match.
    pub fn ne(&self, value: impl Into<V::Value>) -> Where<T> {
        self.compare(Op::Ne, value)
    }

    /// Matches records holding any one of the values; none, if there are no values.
    pub fn is_in<I: Into<V::Value>>(&self, values: impl IntoIterator<Item = I>) -> Where<T> {
        let equals = values.into_iter().map(|value| self.eq(value).filter);
        Where::new(Filter::Any(equals.collect()))
    }

    pub fn asc(&self) -> Order<T> {
        self.order(Direction::Asc)
    }

    pub fn desc(&self) -> Order<T> {
        self.order(Direction::Desc)
    }

    fn order(&self, direction: Direction) -> Order<T> {
        let field = self.name.into();
        Order {
            order_by: OrderBy { field, direction },
            record: PhantomData,
        }
    }
}

impl<T, V: Compared<Value: Ranged>> Field<T, V> {
    pub fn lt(&self, bound: impl Into<V::Value>) -> Where<T> {
        self.compare(Op::Lt, bound)
    }

    pub fn lte(&self, bound: impl Into<V::Value>) -> Where<T> {
        self.compare(Op::Lte, bound)
    }

    pub fn gt(&self, bound: impl Into<V::Value>) -> Where<T> {
        self.compare(Op::Gt, bound)
    }

    pub fn gte(&self, bound: impl Into<V::Value>) -> Where<T> {
        self.compare(Op::Gte, bound)
    }
}

impl<T, V: Compared<Value = String>> Field<T, V> {
    /// Compares bytes, so it is case-sensitive.
    pub fn starts_with(&self, prefix: impl Into<String>) -> Where<T> {
        self.compare(Op::StartsWith, prefix)
    }

    /// Compares bytes, so it is case-sensitive.
    pub fn ends_with(&self, suffix: impl Into<String>) -> Where<T> {
        self.compare(Op::EndsWith, suffix)
    }

    /// Matches strings holding the text anywhere in them. Compares bytes, so it is case-sensitive.
    pub fn includes(&self, text: impl Into<String>) -> Where<T> {
        self.compare(Op::Includes, text)
    }
}

impl<T, V: Compared> Field<T, Vec<V>> {
    /// Matches records whose array holds the value.
    pub fn contains(&self, value: impl Into<V::Value>) -> Where<T> {
        Where::new(Filter::Contains {
            field: self.name.into(),
            value: value.into().into(),
        })
    }
}

impl<T, V> Field<T, Option<V>> {
    /// Matches records holding null in the field; a record without the field does not match.
    pub fn is_null(&self) -> Where<T> {
        Where::new(Filter::Compare {
            field: self.name.into(),
            op: Op::Eq,
            value: Scalar::Null,
        })
    }
}

impl<T> Where<T> {
    fn new(filter: Filter) -> Where<T> {
        Where {
            filter,
            record: PhantomData,
        }
    }

    pub fn and(self, other: Where<T>) -> Where<T> {
        Where::new(Filter::All(vec![self.filter, other.filter]))
    }

    pub fn or(self, other: Where<T>) -> Where<T> {
        Where::new(Filter::Any(vec![self.filter, other.filter]))
    }
}

fn store<T: Serialize>(collection: &str, id: &str, record: &T) -> Result<Json> {
    serde_json::to_value(record).map_err(|error| Error::Invalid(format!("{collection}/{id} cannot be stored: {error}")))
}

fn load<T: DeserializeOwned>(collection: &str, id: &str, values: crate::Values) -> Result<T> {
    serde_json::from_value(Json::Object(values))
        .map_err(|error| Error::Invalid(format!("{collection}/{id} does not fit its record type: {error}")))
}

/// A record type and the collection its records live in. Derived, with `#[collection("name")]`.
pub trait Collection: Sized {
    const NAME: &'static str;

    /// Creates the record. An ID already in use, or deleted, is refused.
    fn insert(&self, tx: &mut Tx, id: &str) -> Result<()>
    where
        Self: Serialize,
    {
        tx.insert(Self::NAME, id, store(Self::NAME, id, self)?)
    }

    /// Sets some fields of a live record, leaving the others alone.
    fn update(tx: &mut Tx, id: &str, sets: impl IntoIterator<Item = Set<Self>>) -> Result<()> {
        let mut patch = crate::Values::new();
        for set in sets {
            let value = set.value.map_err(|error| {
                Error::Invalid(format!(
                    "the value for {:?} of {}/{id} cannot be stored: {error}",
                    set.name,
                    Self::NAME
                ))
            })?;
            patch.insert(set.name.into(), value);
        }
        tx.update(Self::NAME, id, Json::Object(patch))
    }

    /// Deletes a record and retires its ID.
    fn delete(tx: &mut Tx, id: &str) -> Result<()> {
        tx.delete(Self::NAME, id)
    }

    /// The record, or `None` if it is missing or deleted.
    fn get(tx: &mut Tx, id: &str) -> Result<Option<Self>>
    where
        Self: DeserializeOwned,
    {
        let values = tx.get(Self::NAME, id)?;
        values.map(|values| load(Self::NAME, id, values)).transpose()
    }

    /// A query for every live record in ID order, to narrow with `filter`, `order_by`, `offset` and `limit`.
    fn select() -> Select<Self> {
        Select {
            query: Query::default(),
            record: PhantomData,
        }
    }

    /// How many matching records hold each value of `field`, with `None` for records without a
    /// single value there.
    fn count_by<V: Compared>(tx: &mut Tx, field: Field<Self, V>, filter: Option<Where<Self>>) -> Result<BTreeMap<Option<Scalar>, usize>> {
        tx.count_by(Self::NAME, field.name, filter.as_ref().map(|filter| &filter.filter))
    }
}

impl<T: Collection> Select<T> {
    pub fn filter(mut self, filter: Where<T>) -> Select<T> {
        self.query.filter = Some(filter.filter);
        self
    }

    /// By the field, then by record ID, leaving out records without a single value in the field.
    pub fn order_by(mut self, order: Order<T>) -> Select<T> {
        self.query.order_by = vec![order.order_by];
        self
    }

    /// Sorts the records the orders so far leave equal by another field, before their IDs. It
    /// leaves out records without a single value in this field too.
    pub fn then_by(mut self, order: Order<T>) -> Select<T> {
        self.query.order_by.push(order.order_by);
        self
    }

    /// Passes over the first `offset` matches, in the query's order.
    pub fn offset(mut self, offset: usize) -> Select<T> {
        self.query.offset = offset;
        self
    }

    pub fn limit(mut self, limit: usize) -> Select<T> {
        self.query.limit = Some(limit);
        self
    }

    /// How many records match, whatever the offset and limit: the total a paged table shows.
    pub fn count(&self, tx: &mut Tx) -> Result<usize> {
        tx.count(T::NAME, &self.query)
    }

    /// The matching records with their IDs.
    pub fn run(&self, tx: &mut Tx) -> Result<Vec<(String, T)>>
    where
        T: DeserializeOwned,
    {
        let found = tx.query(T::NAME, &self.query)?;
        let records = found.into_iter().map(|found| {
            let record = load(T::NAME, &found.id, found.values)?;
            Ok((found.id, record))
        });
        records.collect()
    }
}
