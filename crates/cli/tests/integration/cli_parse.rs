use clap::Parser;
use rushdino_cli::cli::{Cli, Command};

#[test]
fn parses_core_commands_and_global_url() {
    let start_fg = Cli::try_parse_from(["rushdino", "start", "--foreground"]).unwrap();
    assert!(matches!(
        start_fg.command,
        Command::Start { foreground: true }
    ));

    let start_bg = Cli::try_parse_from(["rushdino", "start"]).unwrap();
    assert!(matches!(
        start_bg.command,
        Command::Start { foreground: false }
    ));

    let dev_default = Cli::try_parse_from(["rushdino", "dev"]).unwrap();
    assert!(matches!(dev_default.command, Command::Dev { fresh: false }));

    let dev_fresh = Cli::try_parse_from(["rushdino", "dev", "--fresh"]).unwrap();
    assert!(matches!(dev_fresh.command, Command::Dev { fresh: true }));

    let status = Cli::try_parse_from([
        "rushdino",
        "--url",
        "https://dino.example.com",
        "status",
        "--json",
    ])
    .unwrap();
    assert_eq!(status.url.as_deref(), Some("https://dino.example.com"));
    assert!(matches!(status.command, Command::Status { json: true }));

    let chat = Cli::try_parse_from([
        "rushdino",
        "chat",
        "hello",
        "world",
        "--conversation",
        "work",
    ])
    .unwrap();
    match chat.command {
        Command::Chat {
            message,
            conversation,
        } => {
            assert_eq!(message, vec!["hello", "world"]);
            assert_eq!(conversation.as_deref(), Some("work"));
        }
        other => panic!("unexpected command: {other:?}"),
    }

    assert!(matches!(
        Cli::try_parse_from(["rushdino", "init"]).unwrap().command,
        Command::Init
    ));
    assert!(matches!(
        Cli::try_parse_from(["rushdino", "stop"]).unwrap().command,
        Command::Stop
    ));
    assert!(matches!(
        Cli::try_parse_from(["rushdino", "restart"])
            .unwrap()
            .command,
        Command::Restart
    ));
}
