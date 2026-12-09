use super::*;

#[test]
fn reads_a_client_file_as_google_cloud_downloads_it() {
    let file = r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","project_id":"rushdino","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","client_secret":"GOCSPX-secret","redirect_uris":["http://localhost"]}}"#;
    let client = client_from_input(ClientInput {
        client_id: None,
        client_secret: None,
        client_json: Some(file.to_owned()),
    })
    .unwrap();
    assert_eq!(client.client_id, "123-abc.apps.googleusercontent.com");
    assert_eq!(client.client_secret.as_deref(), Some("GOCSPX-secret"));

    let typed = client_from_input(ClientInput {
        client_id: Some("  public-client ".into()),
        client_secret: Some("   ".into()),
        client_json: None,
    })
    .unwrap();
    assert_eq!(typed.client_id, "public-client");
    assert_eq!(typed.client_secret, None, "a blank secret is no secret");

    for bad in [
        ClientInput {
            client_id: None,
            client_secret: None,
            client_json: Some("not json".into()),
        },
        ClientInput {
            client_id: None,
            client_secret: None,
            client_json: Some(r#"{"installed":{}}"#.into()),
        },
        ClientInput {
            client_id: Some("two words".into()),
            client_secret: None,
            client_json: None,
        },
    ] {
        assert!(client_from_input(bad).is_err());
    }
}

#[test]
fn names_scopes_and_bots_are_cleaned_or_refused() {
    assert_eq!(valid_name(" gmail ").unwrap(), "gmail");
    for bad in ["", "Gmail", "-x", "a b", "a__b", &"x".repeat(41)] {
        assert!(valid_name(bad).is_err(), "{bad:?}");
    }
    assert_eq!(
        valid_scopes(vec![" a ".into(), "".into(), "a".into(), "b".into()]).unwrap(),
        ["a", "b"]
    );
    assert!(valid_scopes(vec!["a b".into()]).is_err());
    assert_eq!(
        valid_bots(vec![
            "main".into(),
            " writer ".into(),
            "writer".into(),
            "".into()
        ]),
        ["writer"]
    );
}
