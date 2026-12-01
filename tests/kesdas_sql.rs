//! std.kesdas.sql: the SQL query engine over a DataFrame. Every query runs against the
//! same frame, which holds text, numbers and a column with missing values.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The frame every test queries: four rows, three kinds of column, and a rating that
/// is missing for two rows.
const FRAME: &str = r####"import std.kesdas
import kesdas.sql

let sales := DataFrame([
    Series(["north", "south", "north", "east"], name = "region"),
    Series([120, 80, 95, 0], name = "units"),
    Series([2.5, 3.0, 2.5, 1.5], name = "price"),
    Series([4.5, 0.0 / 0.0, 3.5, 0.0 / 0.0], name = "rating"),
])
"####;

fn program(body: &str) -> String {
    format!("{FRAME}\n{body}\n")
}

#[test]
fn select_names_columns_and_where_filters_rows() {
    let output = stdout(&program(
        r####"let big : DataFrame = sql.run(sales, "SELECT region, units, price FROM sales WHERE units >= 90 AND price < 3.0")?
print(big)"####,
    ));
    assert_eq!(
        output,
        "   region  units  price\n0   north    120    2.5\n2   north     95    2.5\n"
    );
}

#[test]
fn group_by_sums_and_counts_each_group() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "SELECT region, SUM(units) AS total, COUNT(*) AS rows, COUNT(rating) AS rated FROM sales GROUP BY region")?)"####,
    ));
    assert_eq!(
        output,
        "   region  total  rows  rated\n0    east      0     1      0\n1   north    215     2      2\n2   south     80     1      0\n"
    );
}

#[test]
fn order_by_sorts_and_limit_keeps_the_top_rows() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "SELECT region, units FROM sales ORDER BY units DESC LIMIT 2")?)
print(sql.run(sales, "SELECT region, units FROM sales ORDER BY 2 ASC LIMIT 1")?)"####,
    ));
    assert_eq!(
        output,
        "   region  units\n0   north    120\n2   north     95\n   region  units\n3    east      0\n"
    );
}

#[test]
fn aggregates_without_group_by_give_one_row() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "SELECT COUNT(*) AS rows, SUM(units) AS total, AVG(units) AS average, MIN(units) AS least, MAX(units) AS most FROM sales")?)"####,
    ));
    assert_eq!(
        output,
        "   rows  total  average  least  most\n0     4    295    73.75      0   120\n"
    );
}

#[test]
fn missing_values_are_read_with_is_null() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "SELECT region, rating FROM sales WHERE rating IS NULL")?)
print(sql.run(sales, "SELECT region FROM sales WHERE rating IS NOT NULL")?)"####,
    ));
    assert_eq!(
        output,
        "   region rating\n1   south    NaN\n3    east    NaN\n   region\n0   north\n2   north\n"
    );
}

#[test]
fn keywords_are_case_insensitive_and_quoted_names_are_columns() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "select * from sales where \"units\" = 95;")?)"####,
    ));
    assert_eq!(
        output,
        "   region  units  price  rating\n2   north     95    2.5     3.5\n"
    );
}

#[test]
fn the_doc_example_prints_what_the_page_says() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "SELECT region, units FROM sales WHERE units >= 90")?)
print(sql.run(sales, "SELECT region, SUM(units) AS units FROM sales GROUP BY region")?)"####,
    ));
    assert_eq!(
        output,
        "   region  units\n0   north    120\n2   north     95\n   region  units\n0    east      0\n1   north    215\n2   south     80\n"
    );
}

#[test]
fn a_query_that_selects_no_rows_keeps_its_columns() {
    let output = stdout(&program(
        r####"print(sql.run(sales, "SELECT region FROM sales WHERE units > 1000")?)
print(sql.run(sales, "SELECT region FROM sales LIMIT 0")?)"####,
    ));
    assert_eq!(
        output,
        "Empty DataFrame\nColumns: [region]\nIndex: []\nEmpty DataFrame\nColumns: [region]\nIndex: []\n"
    );
}

#[test]
fn every_refusal_names_its_position() {
    let output = stdout(&program(
        r####"function message(result : DataFrame or Error) : String =
    match result {
        SqlError.Parse(text) => "parse " + text,
        SqlError.UnknownColumn(text) => "unknown " + text,
        SqlError.Unsupported(text) => "unsupported " + text,
        SqlError.Execution(text) => "execution " + text,
        _ => "accepted",
    }

print(message(sql.run(sales, "SELECT FROM sales")))
print(message(sql.run(sales, "SELECT region FROM sales WHERE region = 'north")))
print(message(sql.run(sales, "SELECT region FROM sales ORDER BY 9")))
print(message(sql.run(sales, "SELECT pricex FROM sales")))
print(message(sql.run(sales, "SELECT region FROM sales JOIN other ON region")))
print(message(sql.run(sales, "SELECT region FROM sales WHERE units > (SELECT 1)")))
print(message(sql.run(sales, "SELECT units + 1 FROM sales")))
print(message(sql.run(sales, "SELECT region, SUM(units) FROM sales")))
print(message(sql.run(sales, "SELECT SUM(region) FROM sales")))"####,
    ));
    assert_eq!(
        output,
        concat!(
            "parse at position 8: expected a column name, but `FROM` is a keyword here; write the name in double quotes\n",
            "parse at position 41: the string literal is not closed\n",
            "parse at position 35: ORDER BY 9 is out of range; the query has 1 output column\n",
            "unknown at position 8: no column named `pricex`; the frame has region, units, price, rating\n",
            "unsupported at position 26: joins are not supported; a query reads one frame\n",
            "unsupported at position 40: a subquery is not supported; a query reads one frame\n",
            "unsupported at position 14: arithmetic is not supported; select a column, an aggregate or `*`\n",
            "unsupported at position 8: the column `region` is selected beside an aggregate, so the query needs GROUP BY region\n",
            "execution at position 8: SUM needs a column of numbers, but `region` holds text\n",
        )
    );
}
