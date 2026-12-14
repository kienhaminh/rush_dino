//! Curated discovery hints for built-in and server-owned tools.

pub(super) struct Metadata {
    pub summary: &'static str,
    pub aliases: &'static [&'static str],
    pub keywords: &'static str,
    pub examples: &'static [&'static str],
}

pub(super) fn lookup(name: &str) -> Option<Metadata> {
    macro_rules! entry {
        ($summary:expr, [$($alias:expr),*], $keywords:expr, [$($example:expr),*]) => {
            Some(Metadata { summary: $summary, aliases: &[$($alias),*], keywords: $keywords, examples: &[$($example),*] })
        };
    }
    match name {
        "write" => entry!(
            "Create or replace a workspace text file.",
            ["write file", "create file"],
            "create write overwrite save whole text content workspace file",
            ["create a new file with this content", "write the complete text to a file"]
        ),
        "edit" => entry!(
            "Replace exact text in a workspace file.",
            ["edit file", "replace text"],
            "edit modify change replace exact text existing file patch",
            ["replace a passage in an existing file", "edit specific lines of a file"]
        ),
        "glob" => entry!(
            "Find file paths matching a glob pattern.",
            ["find files", "glob files"],
            "find list locate files filenames paths matching glob pattern extension",
            ["find files matching a filename pattern", "list source files with a given extension"]
        ),
        "grep" => entry!(
            "Search file contents for matching text or regex.",
            ["search file contents", "grep files"],
            "search find matching text regex contents lines containing string code source files pattern",
            ["search code for a matching line", "find lines containing this string across the source files"]
        ),
        "background_process" => entry!(
            "Start and manage workspace background processes.",
            ["background process", "manage process"],
            "start stop list status logs wait long running process server watcher command",
            ["start a development server in the background", "inspect logs or stop a running process"]
        ),
        "web_search" => entry!(
            "Search the web for pages and snippets.",
            ["search web", "internet search"],
            "internet research news recent articles sources headlines links online",
            ["search the web for documentation", "find current articles and official sources"]
        ),
        "web_fetch" => entry!(
            "Fetch and read a public web page by URL.",
            ["fetch url", "read web page"],
            "read content extract link article text webpage links documentation",
            ["read this public URL", "extract the contents of a link"]
        ),
        "browser" => entry!(
            "Interact with websites in a browser tab.",
            ["web browser", "browser automation"],
            "interactive session site form field screenshot logged login website navigate click fill snapshot",
            ["open and interact with a website", "fill out a form on a site"]
        ),
        "view_image" => entry!(
            "Look at a local image or screenshot with vision.",
            ["inspect image", "open image", "view screenshot"],
            "visual review inspect png jpeg webp picture photograph pixels composition critique",
            ["look at this screenshot", "visually inspect a local picture"]
        ),
        "render_preview" => entry!(
            "Render a local HTML file offline and inspect its appearance.",
            ["html preview", "render html", "visual preview"],
            "local web page viewport screenshot layout responsive design desktop mobile visual review",
            ["preview a local HTML file at mobile width", "render a responsive page for visual review"]
        ),
        "generate_image" => entry!(
            "Generate an image from a visual prompt.",
            ["image generation", "create image"],
            "draw paint illustrate illustration picture png painting artwork sketch landscape watercolor",
            ["generate an illustration", "create a picture from a prompt"]
        ),
        "request_user_input" => entry!(
            "Ask the user for information through a question or form.",
            ["ask user", "input form"],
            "question choices response information survey collect clarification",
            ["ask the user to choose an option", "collect answers in a form"]
        ),
        "update_plan" => entry!(
            "Update the visible milestones of a work plan.",
            ["update plan", "work milestones"],
            "plan progress steps status milestones checklist mark complete in progress",
            ["update the task plan", "mark a milestone complete"]
        ),
        "context_handoff" => entry!(
            "Leave or revise a silent handoff note for another bot.",
            ["handoff note", "leave bot context"],
            "silent write save create leave colleague context",
            ["leave a handoff note for a bot", "save context without notifying a colleague"]
        ),
        "context_handoff_read" => entry!(
            "List or open handoff notes available in this turn.",
            ["read handoff", "handoff notes"],
            "silent notes previous revision open inspect retrieve list history context",
            ["read a handoff note", "retrieve an earlier handoff revision"]
        ),
        "message_agent" => entry!(
            "Send a structured message to a teammate and wake them.",
            ["message teammate", "delegate to bot"],
            "agent inbox direct assignment delegate work deliverable send message reply",
            ["assign work to a teammate", "ask one teammate to review work and return findings"]
        ),
        "team_tasks" => entry!(
            "Manage Board tasks and discover teammates.",
            ["board tasks", "kanban tasks"],
            "task board backlog review assigned agents skills kanban blocked tickets roster teammates",
            ["list Board tasks", "look up the team roster"]
        ),
        "manage_bots" => entry!(
            "Manage team bots, their roles, instructions and reporting relationships.",
            ["manage bots", "create bot"],
            "create delete remove teammate team bot definition reports manager model instructions configure rename main resume role responsibilities inspect",
            ["add or delete teammates", "resume a bot or inspect and edit its role instructions", "read and update this bot's instructions"]
        ),
        "group_chat" => entry!(
            "Manage group chats and send messages to teammates.",
            ["group chat", "group messages"],
            "group chat member invite remove mention thread reply lead history shared space kanban discuss",
            ["create a group chat", "invite a bot to a group", "read a group thread", "start a group discussion"]
        ),
        "routines" => entry!(
            "Manage recurring scheduled routines and their run history.",
            ["recurring routine", "scheduled routine"],
            "schedule recurring periodic automation cron every weekday weekly daily morning history loops runs",
            ["create a recurring routine", "schedule a task every morning"]
        ),
        "follow_up" => entry!(
            "Schedule private checks on a Board assignment.",
            ["assignment follow up", "check board later"],
            "board task watch track assignment once until assigned reminder check later claimed unassigned",
            ["check later whether the Board task is assigned", "watch for someone to claim a ticket"]
        ),
        "skill_search" => entry!(
            "Find installed and enabled skills by name or description.",
            ["find skill", "search skills"],
            "installed enabled skill discovery list lookup description available matching",
            ["find a skill for this task", "list matching installed skills"]
        ),
        "skill_load" => entry!(
            "Load the instructions for an enabled skill by name.",
            ["load skill", "read skill instructions"],
            "skill instructions SKILL.md open guide",
            ["load the named skill", "open the skill guide"]
        ),
        "knowledge" => entry!(
            "Search and open Space or shared team knowledge pages.",
            ["knowledge search", "knowledge pages"],
            "knowledge catalogue space team page citation reference library wiki",
            ["search the Space knowledge catalogue", "open a shared wiki page"]
        ),
        "context_source" => entry!(
            "Read an attached conversation source by revision ID.",
            ["read attached source", "conversation attachment"],
            "source attachment file revision rushdino upload attached document",
            ["read the attached source file", "inspect a chat attachment"]
        ),
        "space" => entry!(
            "Manage Space files and creative documents.",
            ["space files", "space documents"],
            "space files project folders canvas frames video timeline editing song text documents results draft save import export",
            ["list files in a Space", "show saved project deliverables"]
        ),
        "git_remote" => entry!(
            "Push, fetch, pull or clone a Git repository.",
            ["git push", "git fetch", "git pull", "git clone"],
            "git origin upstream remote repository branch sync",
            ["push the current branch to origin", "clone a repository"]
        ),
        "github" => entry!(
            "Use GitHub for pull requests, issues and workflow runs.",
            ["gh", "github cli"],
            "github gh pull request pr issue review release workflow actions checks",
            ["create a GitHub pull request", "view GitHub workflow runs"]
        ),
        "capabilities" => entry!(
            "Explain how to request client coding CLI work.",
            ["client coding capabilities", "coding cli guidance"],
            "client codex coding command capability local machine CLI permission",
            ["check how to request client coding work", "explain client CLI permissions"]
        ),
        "channel_schedule" => entry!(
            "Schedule or cancel a future plain-text Telegram message in a paired DM.",
            ["schedule telegram message", "scheduled channel message"],
            "paired dm future message time cancel",
            ["schedule a Telegram DM", "send a message at a future time"]
        ),
        "channel_send" => entry!(
            "Send Telegram messages, buttons, or media to an eligible channel or paired DM.",
            ["send telegram", "channel message"],
            "telegram message photo media buttons poll post group chat paired dm send",
            ["send a photo to the Telegram channel", "post a poll to a group"]
        ),
        "channel_profile" => entry!(
            "Update the bot's own public Telegram profile.",
            ["telegram profile", "bot profile"],
            "telegram public avatar name profile bio description",
            ["change the bot's Telegram avatar", "edit the public Telegram bio"]
        ),
        "channel_roles" => entry!(
            "Inspect and manage bot seats and participant roles in outside channels.",
            ["channel roles", "channel seats"],
            "telegram participants seats roles permissions membership",
            ["inspect channel seats", "assign a role to a participant"]
        ),
        _ => None,
    }
}
