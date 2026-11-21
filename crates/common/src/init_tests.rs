use super::*;

#[test]
fn config_template_preserves_backslashes_and_quotes_in_paths() {
    let path = Path::new(r#"C:\Users\operator\a "quoted" home"#);
    let config: toml::Value = toml::from_str(&default_config_template(path)).unwrap();
    assert_eq!(config["data_dir"].as_str().unwrap(), path.to_str().unwrap());
    assert_eq!(
        config["db_path"].as_str().unwrap(),
        path.join("data.db").to_str().unwrap()
    );
}
