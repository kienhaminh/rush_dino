use crate::data::{number, read, MAX_ROWS};
use crate::links::{data_file, openable, space_file};
use crate::ChartSeriesSpec;

#[test]
fn csv_reads_quoted_fields_blank_lines_and_other_delimiters() {
    let table = read(
        "sales.csv",
        "\u{feff}Month,Note,Revenue\r\nJan,\"New, big \"\"deal\"\"\",\"1,200\"\r\n\r\nFeb,,900\nMar",
    )
    .expect("reads");
    assert_eq!(table.columns, ["Month", "Note", "Revenue"]);
    assert_eq!(
        table.rows,
        [
            ["Jan", "New, big \"deal\"", "1,200"],
            ["Feb", "", "900"],
            ["Mar", "", ""],
        ]
    );
    let semicolons = read("eu.csv", "Monat;Umsatz\nJan;12\n").expect("reads");
    assert_eq!(semicolons.columns, ["Monat", "Umsatz"]);
    assert!(read("bad.csv", "a,b\n\"open,1\n").is_err());
    assert!(read("empty.csv", "").is_err());
}

#[test]
fn json_reads_records_in_file_order_rows_with_a_header_and_a_wrapped_list() {
    let records = read(
        "sales.json",
        r#"[{"month":"Jan","sales":12,"won":true},{"month":"Feb","sales":9.5,"region":"EU"}]"#,
    )
    .expect("reads");
    assert_eq!(records.columns, ["month", "sales", "won", "region"]);
    assert_eq!(records.rows[1], ["Feb", "9.5", "", "EU"]);
    let rows = read("rows.json", r#"[["Month","Sales"],["Jan",12]]"#).expect("reads");
    assert_eq!(rows.columns, ["Month", "Sales"]);
    assert_eq!(rows.rows, [["Jan", "12"]]);
    let wrapped = read(
        "wrapped.json",
        r#"{"title":"Q1","rows":[{"a":1}],"notes":[]}"#,
    )
    .expect("reads");
    assert_eq!(wrapped.columns, ["a"]);
    assert!(read("bad.json", "{").is_err());
    assert!(read("scalar.json", "3").is_err());
}

#[test]
fn rows_past_the_limit_are_counted_not_kept() {
    let text: String = std::iter::once("n\n".to_owned())
        .chain((0..MAX_ROWS + 5).map(|i| format!("{i}\n")))
        .collect();
    let table = read("big.csv", &text).expect("reads");
    assert_eq!(table.rows.len(), MAX_ROWS);
    assert_eq!(table.dropped_rows, 5);
}

#[test]
fn a_chart_draws_named_columns_or_every_number_column() {
    let table = read(
        "sales.csv",
        "Month,Region,Revenue,Cost\nJan,EU,$1200,800\nFeb,US,900,n/a\n",
    )
    .expect("reads");
    let all = table.chart(None, &[]).expect("draws");
    assert_eq!(all.labels, ["Jan", "Feb"]);
    let names: Vec<&str> = all.series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Revenue"], "Cost has a word in it, Region is text");
    assert_eq!(all.series[0].values, [1200.0, 900.0]);

    let named = table
        .chart(
            Some("region"),
            &[ChartSeriesSpec {
                name: "Spend".into(),
                values: Vec::new(),
                exprs: Vec::new(),
                column: Some("cost".into()),
                tone: None,
            }],
        )
        .expect("draws");
    assert_eq!(named.labels, ["EU", "US"]);
    assert_eq!(named.series[0].name, "Spend");
    assert_eq!(named.series[0].values, [800.0, 0.0]);
    assert_eq!(
        table.chart(Some("Week"), &[]).unwrap_err(),
        "has no column `Week`"
    );
    let picked = table
        .pick(&["Revenue".into(), "month".into()])
        .expect("picks");
    assert_eq!(picked.columns, ["Revenue", "Month"]);
    assert_eq!(picked.rows[0], ["$1200", "Jan"]);
}

#[test]
fn numbers_read_currency_percent_and_thousands() {
    assert_eq!(number(" $1,200.5 "), Some(1200.5));
    assert_eq!(number("12%"), Some(12.0));
    assert_eq!(number("-3"), Some(-3.0));
    assert_eq!(number("n/a"), None);
    assert_eq!(number(""), None);
}

#[test]
fn links_stay_inside_a_space_or_on_the_web() {
    let file = space_file("rushdino://space/s1/reports%2FQ3%20plan.md").expect("a Space file");
    assert_eq!(file.space_id, "s1");
    assert_eq!(file.path, "reports/Q3 plan.md");
    assert_eq!(file.name(), "Q3 plan.md");
    for outside in [
        "rushdino://space/s1/..%2Fetc%2Fpasswd",
        "rushdino://space/s1/%2Fetc%2Fpasswd",
        "rushdino://space//a.md",
        "rushdino://space/s1/a%ZZ",
        "rushdino://space/s1/C:%5Cwin.ini",
    ] {
        assert!(space_file(outside).is_none(), "{outside}");
    }
    assert!(openable("https://docs.rushdino.app"));
    assert!(!openable("https://"));
    assert!(!openable("javascript:alert(1)"));
    assert!(data_file("rushdino://space/s1/sales.CSV").is_ok());
    assert!(data_file("rushdino://space/s1/sales.xlsx").is_err());
}
