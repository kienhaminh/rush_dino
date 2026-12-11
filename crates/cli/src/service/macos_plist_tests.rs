use super::*;

#[test]
fn launch_agent_preserves_custom_home_and_xml_characters() {
    let plist = render(
        "/apps/a&b/rushdino",
        "/tmp/agent.log",
        Path::new("/Users/op"),
        Path::new("/tmp/a<b>"),
    );
    assert!(plist.contains("<string>--managed</string>"));
    assert!(plist.contains("<key>RUSHDINO_HOME</key><string>/tmp/a&lt;b&gt;</string>"));
    assert!(plist.contains("<string>/apps/a&amp;b/rushdino</string>"));
}
