use symul_content_primitives::export_name::html_export_leaf;

#[test]
fn supplies_one_visible_html_leaf_and_treats_bom_as_a_separator() {
    assert_eq!(
        html_export_leaf("  Field\u{feff}notes  "),
        "page-Field-notes.html"
    );
    assert_eq!(html_export_leaf("../C:\\COM1 .svg"), "page-C-COM1-svg.html");
    assert_eq!(
        html_export_leaf("A\u{202e}B\0C:renamed"),
        "page-A-B-C-renamed.html"
    );
    assert_eq!(html_export_leaf("CON"), "page-CON.html");
    assert_eq!(html_export_leaf(""), "page.html");
    assert_eq!(html_export_leaf("...\u{feff}/"), "page.html");
}

#[test]
fn respects_both_title_budgets_on_scalar_boundaries() {
    let ascii = "a".repeat(160);
    assert_eq!(
        html_export_leaf(&ascii),
        format!("page-{}.html", "a".repeat(120))
    );
    let wide = "𐐷".repeat(70);
    assert_eq!(
        html_export_leaf(&wide),
        format!("page-{}.html", "𐐷".repeat(45))
    );
    let joined = format!("{} z", "a".repeat(119));
    assert_eq!(
        html_export_leaf(&joined),
        format!("page-{}.html", "a".repeat(119))
    );
}

#[test]
fn does_not_scan_past_the_bounded_title_prefix() {
    let title = format!("{}a", " ".repeat(2_048));
    assert_eq!(html_export_leaf(&title), "page.html");
    let almost = format!("{}a", " ".repeat(2_047));
    assert_eq!(html_export_leaf(&almost), "page-a.html");
}
