use rushdino_agent::helpers::html::strip_html;

#[test]
fn strip_html_removes_scripts_styles_tags_and_decodes_entities() {
    let html = r#"
        <html>
          <head>
            <style>body { color: red; }</style>
            <script>alert('x');</script>
          </head>
          <body>
            <h1>Hello &amp; Welcome</h1>
            <p>A &lt; B &gt; C &quot;ok&quot; &#39;yo&#39;&nbsp;end</p>
          </body>
        </html>
    "#;
    let stripped = strip_html(html);
    assert!(!stripped.contains("alert"));
    assert!(!stripped.contains("color: red"));
    assert!(!stripped.contains("<h1>"));
    assert!(stripped.contains("Hello & Welcome"));
    assert!(stripped.contains("A < B > C \"ok\" 'yo' end"));
}
