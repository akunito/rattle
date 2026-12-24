// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Rules that no other test file holds on its own: every comparison, the
//! truth tables of AND and OR, the order in which operators bind, and
//! what is refused before a row is read. The WHERE of a grouped query, its
//! SELECT list and a plain one are evaluated by separate code, so a rule is
//! asked of each.

use crate::engine::{self, Output, Tables};
use crate::file::{self, MAGIC};
use crate::join::MAX_JOINS;
use crate::parse::{self, MAX_DEPTH, MAX_TOKENS};
use crate::store::Database;
use crate::value::Value;

fn int(n: i64) -> Value {
    Value::Int(n)
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

fn run(tables: &mut Tables, sql: &str) -> Result<Output, String> {
    let (statement, wanted) = parse::parse(sql)?;
    assert_eq!(wanted, 0, "{sql}");
    engine::run(tables, &statement, &[])
}

fn rows(tables: &mut Tables, sql: &str) -> Vec<Vec<Value>> {
    run(tables, sql).unwrap_or_else(|e| panic!("{sql}: {e}")).rows
}

fn refused(tables: &mut Tables, sql: &str, why: &str) {
    let error = run(tables, sql).expect_err(sql);
    assert!(error.contains(why), "{sql}: {error}");
}

/// Three rows; the price of the second is NULL.
fn shop() -> Tables {
    let mut tables = Tables::new();
    run(&mut tables, "CREATE TABLE item (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price INTEGER)").unwrap();
    run(&mut tables, "INSERT INTO item VALUES (1, 'tea', 3), (2, 'cake', NULL), (3, 'bread', 2)").unwrap();
    tables
}

/// A table with one row, and one with none.
fn one_and_none() -> Tables {
    let mut tables = Tables::new();
    run(&mut tables, "CREATE TABLE one (x INTEGER, s TEXT)").unwrap();
    run(&mut tables, "INSERT INTO one VALUES (1, 'a')").unwrap();
    run(&mut tables, "CREATE TABLE none (x INTEGER, s TEXT)").unwrap();
    tables
}

/// What a constant expression gives in the SELECT list of a plain query and
/// of a grouped one: they agree.
fn value(expr: &str) -> Value {
    let mut t = one_and_none();
    let plain = rows(&mut t, &format!("SELECT {expr} FROM one"))[0][0].clone();
    let grouped = rows(&mut t, &format!("SELECT {expr}, count(x) FROM one"))[0][0].clone();
    assert_eq!(plain, grouped, "{expr}");
    plain
}

// ---- comparisons and truth --------------------------------------------

#[test]
fn each_comparison_holds_for_exactly_its_pairs() {
    let holds: [(&str, fn(i64, i64) -> bool); 7] = [
        ("=", |a, b| a == b),
        ("!=", |a, b| a != b),
        ("<>", |a, b| a != b),
        ("<", |a, b| a < b),
        ("<=", |a, b| a <= b),
        (">", |a, b| a > b),
        (">=", |a, b| a >= b),
    ];
    let mut t = one_and_none();
    for (op, holds) in holds {
        for (a, b) in [(1, 1), (1, 2), (2, 1)] {
            let wanted = i64::from(holds(a, b));
            for expr in [format!("{a} {op} {b}"), format!("'{a}' {op} '{b}'")] {
                assert_eq!(value(&expr), int(wanted), "{expr}");
                // As a WHERE, of a plain query and of a grouped one.
                for count in ["count(*)", "count(x)"] {
                    let sql = format!("SELECT {count} FROM one WHERE {expr}");
                    assert_eq!(rows(&mut t, &sql), vec![vec![int(wanted)]], "{sql}");
                }
            }
        }
    }
}

#[test]
fn and_or_and_not_take_an_unknown_side() {
    let (no, yes, unknown) = (int(0), int(1), Value::Null);
    for (a, b, and, or) in [
        ("1", "1", &yes, &yes),
        ("1", "0", &no, &yes),
        ("1", "NULL", &unknown, &yes),
        ("0", "0", &no, &no),
        ("0", "NULL", &no, &unknown),
        ("NULL", "NULL", &unknown, &unknown),
    ] {
        for (a, b) in [(a, b), (b, a)] {
            assert_eq!(value(&format!("{a} AND {b}")), *and, "{a} AND {b}");
            assert_eq!(value(&format!("{a} OR {b}")), *or, "{a} OR {b}");
        }
    }
    assert_eq!(value("NOT NULL"), unknown);
    // Unknown stays unknown under NOT, so neither query keeps the row.
    let mut t = shop();
    assert_eq!(rows(&mut t, "SELECT id FROM item WHERE NOT price"), Vec::<Vec<Value>>::new());
    assert_eq!(rows(&mut t, "SELECT count(id) FROM item WHERE NOT price"), vec![vec![int(0)]]);
    // Every number but zero is true.
    assert_eq!(value("NOT -1"), no);
}

#[test]
fn is_null_is_a_value_too() {
    assert_eq!(value("NULL IS NULL"), int(1));
    assert_eq!(value("1 IS NULL"), int(0));
    assert_eq!(value("NULL IS NOT NULL"), int(0));
    assert_eq!(value("1 IS NOT NULL"), int(1));
}

#[test]
fn numbers_sort_before_text() {
    assert!(int(i64::MAX) < text(""));
    assert!(Value::Null < int(i64::MIN));
}

#[test]
fn a_group_whose_having_is_unknown_is_dropped() {
    let mut t = shop();
    let sql = "SELECT name FROM item GROUP BY name HAVING sum(price) < 100";
    assert_eq!(rows(&mut t, sql), vec![vec![text("bread")], vec![text("tea")]]);
}

#[test]
fn a_join_drops_the_pairs_whose_condition_is_unknown() {
    let mut t = shop();
    let sql = "SELECT a.id, b.id FROM item a JOIN item b ON a.price < b.price";
    assert_eq!(rows(&mut t, sql), vec![vec![int(3), int(1)]]);
}

#[test]
fn the_smallest_integer_has_no_negative_in_a_group_either() {
    let mut t = one_and_none();
    run(&mut t, "UPDATE one SET x = -9223372036854775807 - 1").unwrap();
    refused(&mut t, "SELECT -x FROM one", "overflowed");
    refused(&mut t, "SELECT -min(x) FROM one", "overflowed");
}

// ---- reading the text -------------------------------------------------

#[test]
fn operators_bind_in_the_order_of_sql() {
    assert_eq!(value("1 + 2 * 3"), int(7));
    assert_eq!(value("2 * 3 + 1"), int(7));
    assert_eq!(value("10 - 4 - 3"), int(3));
    assert_eq!(value("1 OR 0 AND 0"), int(1));
    assert_eq!(value("0 AND 0 OR 1"), int(1));
    assert_eq!(value("(1 OR 0) AND 0"), int(0));
    assert_eq!(value("NOT 0 AND 0"), int(0));
    assert_eq!(value("1 + 1 = 2"), int(1));
}

#[test]
fn text_comments_and_names_are_read_to_their_end() {
    assert_eq!(value("'it''s'"), text("it's"));
    let mut t = shop();
    assert_eq!(rows(&mut t, "SELECT id -- not; here\nFROM item WHERE id = 1 -- nor here"), vec![vec![int(1)]]);
    run(&mut t, "CREATE TABLE _t (_x INT)").unwrap();
    run(&mut t, "INSERT INTO _t VALUES (4)").unwrap();
    assert_eq!(rows(&mut t, "SELECT _x FROM _t"), vec![vec![int(4)]]);
    refused(&mut t, "SELECT id FROM item WHERE name = 'tea", "a string is not closed");
}

#[test]
fn a_missing_word_is_an_error() {
    for (sql, why) in [
        ("SELECT (1 + 2 FROM item", "expected )"),
        ("CREATE TABLE b (x BLOB)", "INTEGER or TEXT"),
        ("CREATE TABLE b (x INT PRIMARY)", "expected KEY"),
        ("SELECT * FROM a JOIN b x a.id = x.id", "expected ON"),
        ("INSERT item VALUES (9, 'x', 1)", "expected INTO"),
        ("INSERT INTO item (id, name) (9, 'x')", "expected VALUES"),
        ("SELECT sum(x), id IS 1 FROM a", "expected NULL"),
    ] {
        let error = parse::parse(sql).expect_err(sql);
        assert!(error.contains(why), "{sql}: {error}");
    }
}

#[test]
fn a_count_of_all_rows_takes_a_name() {
    let out = run(&mut shop(), "SELECT count(*) AS n FROM item").unwrap();
    assert_eq!((out.columns, out.rows), (vec!["n".to_string()], vec![vec![int(3)]]));
}

#[test]
fn a_statement_has_a_most_of_tokens() {
    let with = |n: usize| parse::parse(&format!("BEGIN{}", ";".repeat(n - 1))).unwrap_err();
    assert_eq!(with(MAX_TOKENS), "more after the end of the statement");
    assert_eq!(with(MAX_TOKENS + 1), format!("more than {MAX_TOKENS} tokens"));
}

/// The limit is on the depth, not on how many operators there are.
#[test]
fn a_wide_and_shallow_expression_is_taken() {
    for op in ["OR", "AND", "+", "*"] {
        let mut expr = "1".to_string();
        for _ in 0..7 {
            expr = format!("({expr}) {op} ({expr})");
        }
        assert!(parse::parse(&format!("SELECT {expr} FROM t")).is_ok(), "{op}");
    }
}

#[test]
fn the_depth_counts_the_argument_of_an_aggregate_and_the_right_side() {
    let deep = |levels: usize| (0..levels).fold("x".to_string(), |inner, _| format!("1 + ({inner})"));
    // Each is this deep on its own.
    for (start, depth) in [
        (format!("sum({})", "- ".repeat(20) + "x"), 22),
        (format!("count({})", "- ".repeat(20) + "x"), 22),
        (format!("({})", deep(20)), 21),
    ] {
        let chain = |n: usize| parse::parse(&format!("SELECT {start}{} FROM t", " + 1".repeat(n)));
        assert!(chain(MAX_DEPTH - depth).is_ok(), "{start}");
        assert!(chain(MAX_DEPTH - depth + 1).unwrap_err().contains("nests deeper"), "{start}");
    }
}

// ---- what is refused --------------------------------------------------

#[test]
fn a_grouped_query_is_checked_whole_before_a_row_is_read() {
    let mut t = one_and_none();
    // The table has no row, so nothing is evaluated.
    for (sql, why) in [
        ("SELECT count(count(x)) FROM none", "nested"),
        ("SELECT -sum(sum(x)) FROM none", "nested"),
        ("SELECT sum(sum(x)) + 1 FROM none", "nested"),
        ("SELECT 1 + sum(sum(x)) FROM none", "nested"),
        ("SELECT -sum(s) FROM none", "can't take text"),
        ("SELECT sum(s) + 1 FROM none", "can't take text"),
        ("SELECT 1 + sum(s) FROM none", "can't take text"),
        ("SELECT x FROM none GROUP BY x HAVING sum(s) > 1", "can't take text"),
        ("SELECT x FROM none GROUP BY x ORDER BY sum(s)", "can't take text"),
        ("SELECT * FROM none GROUP BY x", "SELECT *"),
    ] {
        refused(&mut t, sql, why);
    }
    for sql in [
        "SELECT count(*) FROM one HAVING x > 0",
        "SELECT sum(x) FROM one ORDER BY s",
        "SELECT s || 'b', sum(x) FROM one",
        "SELECT 'b' || s, sum(x) FROM one",
    ] {
        refused(&mut t, sql, "must be in GROUP BY");
    }
}

#[test]
fn an_aggregate_is_found_wherever_it_stands() {
    let mut t = shop();
    assert_eq!(rows(&mut t, "SELECT sum(price) IS NULL FROM item"), vec![vec![int(0)]]);
    assert_eq!(rows(&mut t, "SELECT sum(price) + 1 FROM item"), vec![vec![int(6)]]);
    assert_eq!(rows(&mut t, "SELECT 1 + sum(price) FROM item"), vec![vec![int(6)]]);
    assert_eq!(rows(&mut t, "SELECT 1 FROM item ORDER BY sum(price)"), vec![vec![int(1)]]);
    assert_eq!(rows(&mut t, "SELECT sum(price) FROM item HAVING sum(item.price) > 5"), Vec::<Vec<Value>>::new());
}

#[test]
fn a_statement_that_cannot_be_right_changes_nothing() {
    let mut t = shop();
    let before = t.clone();
    refused(&mut t, "INSERT INTO item VALUES (9, 'x', 1, 2)", "4 values for 3 columns");
    refused(&mut t, "INSERT INTO item VALUES (9, 'x', price)", "price: no column can be named here");
    refused(&mut t, "INSERT INTO item VALUES ('it''s', 'x', 1)", "column id: 'it''s' does not fit Integer");
    refused(&mut t, "DROP TABLE nope", "no table nope");
    assert_eq!(t, before);
}

/// Each SET reads the row as it was, whether the key finds it or a scan.
#[test]
fn an_update_reads_the_old_row() {
    for filter in ["id = 1", "name = 'tea'"] {
        let mut t = shop();
        run(&mut t, &format!("UPDATE item SET id = id + 10, price = id WHERE {filter}")).unwrap();
        assert_eq!(rows(&mut t, "SELECT id, price FROM item WHERE name = 'tea'"), vec![vec![int(11), int(1)]]);
    }
}

#[test]
fn each_row_of_one_insert_is_found_by_its_key() {
    let mut t = shop();
    run(&mut t, "INSERT INTO item VALUES (7, 'jam', 7), (8, 'milk', 8), (9, 'rice', 9)").unwrap();
    for id in 7..10 {
        assert_eq!(rows(&mut t, &format!("SELECT price FROM item WHERE id = {id}")), vec![vec![int(id)]]);
    }
}

// ---- joins ------------------------------------------------------------

#[test]
fn a_condition_on_the_new_table_alone_is_no_key() {
    let mut t = one_and_none();
    run(&mut t, "CREATE TABLE pair (a INTEGER, b INTEGER)").unwrap();
    run(&mut t, "INSERT INTO pair VALUES (1, 1), (1, 2), (3, 3)").unwrap();
    let sql = "SELECT one.x, pair.a FROM one JOIN pair ON pair.a = pair.b";
    assert_eq!(rows(&mut t, sql), vec![vec![int(1), int(1)], vec![int(1), int(3)]]);
    refused(&mut t, "SELECT one.x FROM one JOIN none ON none.y = 1", "no column none.y");
}

#[test]
fn a_join_may_reach_each_limit() {
    let mut t = one_and_none();
    let joins = (0..MAX_JOINS).map(|i| format!(" JOIN one t{i} ON 1")).collect::<String>();
    assert_eq!(rows(&mut t, &format!("SELECT count(*) FROM one{joins}")), vec![vec![int(1)]]);
}

#[test]
fn the_work_of_a_join_counts_its_condition_and_adds_up() {
    let mut t = Tables::new();
    run(&mut t, "CREATE TABLE a (x INTEGER)").unwrap();
    let values: Vec<String> = (0..300).map(|i| format!("({i})")).collect();
    run(&mut t, &format!("INSERT INTO a VALUES {}", values.join(","))).unwrap();
    // 511 nodes for each of 90,000 pairs.
    let on = (0..8).fold("0".to_string(), |expr, _| format!("({expr}) + ({expr})"));
    refused(&mut t, &format!("SELECT count(*) FROM a p JOIN a q ON {on}"), "values at most");
    // Two joins of 255 nodes: each is under the limit, both are over it.
    let on = (0..7).fold("0".to_string(), |expr, _| format!("({expr}) + ({expr})"));
    let once = format!("SELECT count(*) FROM a p JOIN a q ON p.x = 0 AND q.x = q.x + ({on})");
    assert_eq!(rows(&mut t, &once), vec![vec![int(300)]]);
    refused(&mut t, &format!("{once} JOIN a r ON r.x = r.x + ({on})"), "values at most");
}

// ---- the file ---------------------------------------------------------

/// A file with a good sum whose body has "bytes" at "at" from its end.
fn crafted(tables: &Tables, from_end: usize, bytes: &[u8]) -> Result<Tables, String> {
    let mut body = file::encode(tables);
    body.truncate(body.len() - 8);
    let at = body.len() - from_end;
    body.splice(at..body.len().min(at + bytes.len()), bytes.iter().copied());
    file::decode(&resum(body))
}

/// The body with its FNV-1a 64 sum.
fn resum(mut body: Vec<u8>) -> Vec<u8> {
    let sum = body.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    body.extend_from_slice(&sum.to_le_bytes());
    body
}

#[test]
fn a_crafted_byte_of_a_file_is_refused() {
    let mut t = Tables::new();
    run(&mut t, "CREATE TABLE a (x INTEGER)").unwrap();
    run(&mut t, "INSERT INTO a VALUES (7)").unwrap();
    // The end of the body: the type, the flags, how many rows (8 bytes), what
    // the value is, the value (8 bytes).
    assert_eq!(crafted(&t, 9, &[1]), Ok(t.clone()));
    for (from_end, bytes, why) in [
        (19, &[2][..], "column x: unknown type"),
        (18, &[4], "column x: unknown flags"),
        (9, &[3], "table a: unknown value"),
        // The column is TEXT now, and its value still a number.
        (19, &[1], "table a: column x: 7 does not fit Text"),
        (0, &[0], "bytes after the last table"),
    ] {
        assert_eq!(crafted(&t, from_end, bytes), Err(why.to_string()));
    }
    // Another version of the format.
    let mut body = MAGIC.to_vec();
    body[MAGIC.len() - 2] = b'2';
    body.extend_from_slice(&0u64.to_le_bytes());
    assert_eq!(file::decode(&resum(body)), Err("not a database file".to_string()));
    // One table twice.
    run(&mut t, "CREATE TABLE b (x INTEGER)").unwrap();
    let mut body = file::encode(&t);
    body.truncate(body.len() - 8);
    let at = body.iter().rposition(|&b| b == b'b').unwrap();
    body[at] = b'a';
    assert_eq!(file::decode(&resum(body)), Err("table a is there twice".to_string()));
}

/// Only a file that is not there is a new database.
#[test]
fn a_path_that_cannot_be_read_is_an_error() {
    assert!(Database::open(&std::env::temp_dir()).is_err());
}
