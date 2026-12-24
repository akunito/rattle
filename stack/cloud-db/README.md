# cloud-db

Reads and writes items in a document or key-value database of a cloud:
get, put, delete and query, in one module for each database.

| Module | Database | An item | A write that must not overwrite another |
| --- | --- | --- | --- |
| `dynamodb` | DynamoDB of AWS | `Item`: attributes with DynamoDB's types | `If::Equals`, on an attribute that you count up |
| `firestore` | Firestore of Google Cloud | `Fields`, with Firestore's types | `When::Unchanged`, with the version that the service gives |
| `cosmos` | Cosmos DB of Azure (API for NoSQL) | a JSON object | the same |

There is no common type for the items: each service has values that another
cannot hold, and nothing is changed on the way.

## Read this first

This is plain Rust, **tested and not proved**, and it has had **no outside
review**. It was **never run against a real service**: the tests use answers
in the form of the services' documentation, over a socket on the same machine.

## DynamoDB

```rust
let table = Table::new("eu-central-1", "Thread", Keys::from_env()?, roots)?;
let key = Item::from([("ForumName".to_string(), "Rust".into()), ("Subject".to_string(), "How?".into())]);
let mut item = table.get(&key)?.ok_or("no such item")?;
let seen = item.insert("Version".to_string(), 8.into()).ok_or("no version")?;
match table.put(&item, If::Equals("Version", &seen)) {
    Err(Error::Changed) => { /* somebody else wrote it: read it again */ }
    done => done?,
}
```

On AWS Lambda, `Keys::from_env` finds the keys; in a container with a role,
[`Keys::of`](../aws/README.md#keys) does.

`If::Absent("ForumName")` writes only when there is no such item yet.
`Query::all("ForumName", &forum)` asks for a partition; its fields choose a
part of the sort keys, the order, the size of a page and where to go on.

## Firestore

```rust
let tokens = Arc::new(Tokens::of_this_machine()); // or Tokens::of_key_file_for(text, firestore::SCOPE, roots)
let db = Database::new("my-project", "(default)", tokens, roots)?;
let mut user = db.get(&["users", "ada"])?.ok_or("no such document")?;
user.fields.insert("visits".to_string(), 8.into());
match db.put(&["users", "ada"], &user.fields, When::Unchanged(&user.version)) {
    Err(Error::Changed) => { /* read it again */ }
    done => { done?; }
}
```

A path is a list of names, a collection and a document in turn. `query` takes
fields that must have a value, one field that orders the documents with a part
of its values, and the last document of the page before. `Tokens` is the one of
[`google-storage`](../google-storage/README.md).

## Cosmos DB

```rust
let users = Container::new("my-account", "app", "users", &key, roots)?;
let london = [Value::String("London".into())]; // the value of the partition key
let ada = users.get(&london, "ada")?.ok_or("no such item")?;
let seen = cosmos::version(&ada).ok_or("no version")?;
users.put(&london, &ada, When::Unchanged(seen))?;
let adults = Query { partition: &london, sql: "SELECT * FROM c WHERE c.age >= @age",
    parameters: &[("@age", &Value::Number(18.0))], limit: 100, after: None };
let page = users.query(&adults)?;
```

The text of a query has to be a part of the program (`&'static str`); what a user
wrote goes into its parameters. A read sees the writes that the same
`Container` did before (session consistency).

## The properties it keeps

Tested in `src/tests.rs` and `src/tests/`:

- a write whose condition does not hold changes nothing and gives
  `Error::Changed`;
- a name or a value of the caller is never a part of an expression or a query,
  and no name leads to another place: one with a `/`, `..` or a name that the
  service keeps for itself is refused;
- a number keeps what the service keeps: DynamoDB's is text here, Firestore's
  whole numbers are `i64`, and those of Cosmos DB are 64-bit floating point there
  too;
- a number that JSON cannot hold (NaN, infinite) never becomes a null: Firestore
  has words for them, and for Cosmos DB they are refused;
- an item that cannot be read whole, for example one with a type that is not
  known here, is an error, never an item with less in it; so is another item
  than the one asked for, and a query that breaks off;
- reads in DynamoDB and Firestore see the last write;
- an error holds nothing of an item;
- a token, a signature or a key goes over https only, or to this machine.

What [`aws`](../aws/README.md) keeps holds for DynamoDB too: every request signed,
the keys never printed.

## Limits

- No request is sent twice, but for one whose token Firestore refused: that one
  is sent again with a new token. After `Error::Busy` the same can be sent again;
  after a lost answer or a status from 500 on, a write may have been done, so
  read the item first.
- One item in a write. No update of single fields, no transactions, no batches,
  no making of tables or indexes.
- DynamoDB: one condition for a write; no scan of a whole table, no other
  index, no filter.
- Firestore: a query is on one collection, with "and" only, and it orders by a
  field of the document itself, not of a map in it. One that needs an index
  which is not there is refused with `FAILED_PRECONDITION`.
- Cosmos DB: the account's key only, no Entra ID; a query is on one value of the
  partition key. The documentation does not say how the answer for a missing
  container differs from that for a missing item, so `get` may give `None` for both.
  With more than one region that takes writes, a read may miss a write that
  another region took. The versions of these session marks are kept in memory.
  If somebody deletes the container and makes it again under the same name, each
  read gives `Error::Busy` until you call `Container::forget_session`.
- An answer has at most 16 MiB. A query of Firestore with a high `limit` can be
  longer and is then an error: ask for less at a time.
- `Debug` of an item prints it.
