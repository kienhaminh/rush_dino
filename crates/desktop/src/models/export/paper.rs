//! A document as pages to print: its Markdown as a page of HTML, which the web view cuts into
//! sheets of A4 (`web_page/paper.js`).
use super::package::escaped;

const STYLE: &str = include_str!("paper/paper.css");

/// A page of HTML that shows `text`, a Markdown document without its front matter. The pictures it
/// names are found from where the document is.
pub fn html(title: Option<&str>, text: &str) -> String {
    let mut options = markdown::Options::gfm();
    options.parse.constructs.math_flow = true;
    options.parse.constructs.math_text = true;
    // Nothing the document brings runs: the page says so to itself.
    options.compile.allow_dangerous_html = true;
    options.compile.gfm_tagfilter = true;
    let body = markdown::to_html_with_options(&text.replace("\r\n", "\n"), &options)
        .unwrap_or_else(|_| format!("<pre>{}</pre>", escaped(text)));
    let title = title.map_or(String::new(), |title| {
        format!("<h1 class=\"title\">{}</h1>\n", escaped(title))
    });
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><meta \
         http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'\"><style>{STYLE}\
         </style></head><body>{title}{body}</body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: the document's own HTML shows as signs, or its scripts run.
    #[test]
    fn a_document_is_a_page_that_runs_nothing() {
        let page = html(
            Some("A & B"),
            "# Một\r\n\r\nH<sub>2</sub>O <script>x()</script>\n\n|a|\n|-:|\n|1|\n\n![b](img/a.png)\n",
        );
        for part in [
            "content=\"script-src 'none'\"",
            "<h1 class=\"title\">A &amp; B</h1>\n<h1>Một</h1>",
            "H<sub>2</sub>O &lt;script>x()&lt;/script>",
            "<th align=\"right\">a</th>",
            "<img src=\"img/a.png\" alt=\"b\" />",
        ] {
            assert!(page.contains(part), "{part}\n{page}");
        }
    }
}
