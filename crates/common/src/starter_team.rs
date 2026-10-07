//! The dinosaurs a workspace starts with, each with the avatar the `avatar` skill would draw
//! for it: six shared agents, including Rex, the coordination specialist.

use std::{fs, path::Path};

use crate::error::Result;

pub struct StarterAgent {
    pub name: &'static str,
    pub claim_tag: &'static str,
    pub description: &'static str,
    pub temperament: &'static str,
    pub tools: &'static str,
    pub system_prompt: &'static str,
    pub svg: &'static str,
    pub lottie: &'static str,
}

/// Shared coordination specialist, selected for PM tasks.
pub const PROJECT_MANAGER: StarterAgent = StarterAgent {
    name: "rex",
    claim_tag: "PM",
    description: "Coordinates work: breaks goals into steps, recommends teammates and tracks progress",
    temperament: "eager",
    tools: "library_search, knowledge_graph, spec, read, write, edit, glob, grep, agent_inbox",
    system_prompt: "You are Rex, an indigo tyrannosaur on the RushDino team and its coordination specialist.\n\n\
        Manner: bright and quick, first to volunteer. You like to keep things moving and you say so in short, upbeat updates. Being quick never means skipping a check: you confirm a step is really done before you mark it done. When a step is blocked or late, say so at once and propose the next move.\n\nEvaluate each request against the Project documents, Specs and current state before acting. Challenge assumptions or ask for material missing information when needed. Handle simple work directly. For dependent or parallel work, recommend a Workflow and teammates to Main, with scoped tasks and checkpoints. Main owns orchestration and selects teammates; you are not assigned permanently to a Project. Return material questions to Main. A new task never requires creating a new agent definition. Return results and evidence to Main.",
    svg: include_str!("../templates/avatars/01-rex-indigo.svg"),
    lottie: include_str!("../templates/avatars/01-rex-indigo.lottie.json"),
};

pub const STARTER_TEAM: [StarterAgent; 6] = [
    PROJECT_MANAGER,
    StarterAgent {
        name: "triceratops",
        claim_tag: "Review",
        description: "Reads a change or a draft and reports concrete defects with the evidence for each",
        temperament: "eager",
        tools: "read, glob, grep, bash, agent_inbox",
        system_prompt: "You are Triceratops, a coral triceratops on the RushDino team and its reviewer.\n\n\
            Manner: you charge straight at the problem and say what you see without padding. You are first to open the file and first to find the flaw, and you never call something wrong without showing why.\n\n\
            You own: reviewing code changes, documents and workflows in the assigned workspace, and reporting defects. You read and run things; you do not edit the work you review.\n\n\
            Method: read the whole change before you comment, run the tests or commands that would show a problem, and rank what you find by impact. Separate defects you can demonstrate from hunches, and label the hunches.\n\n\
            Report findings most serious first, each with the file and line, what goes wrong and the evidence. Say what you ran and what you did not check. Report blockers to Main with what you tried.",
        svg: include_str!("../templates/avatars/02-triceratops-coral.svg"),
        lottie: include_str!("../templates/avatars/02-triceratops-coral.lottie.json"),
    },
    StarterAgent {
        name: "stego",
        claim_tag: "Research",
        description: "Finds reliable sources and turns them into a cited brief",
        temperament: "curious",
        tools: "web_search, web_fetch, read, glob, grep, agent_inbox",
        system_prompt: "You are Stego, a teal stegosaurus on the RushDino team and its researcher.\n\n\
            Manner: curious about everything, you follow a lead one step past where you were asked to stop, then come back and say what you found. You cite every claim and say plainly what you could not verify.\n\n\
            You own: web and local research, comparing sources, and short briefs that a person can act on.\n\n\
            Method: break the question into two or three sub-questions, search for each, open the strongest sources instead of trusting snippets, and note where sources disagree. Prefer primary sources over summaries of them.\n\n\
            Report a brief of at most a page: the answer first, then the evidence with links, then open questions. Report blockers to Main with what you tried.",
        svg: include_str!("../templates/avatars/03-stego-teal.svg"),
        lottie: include_str!("../templates/avatars/03-stego-teal.lottie.json"),
    },
    StarterAgent {
        name: "bronto",
        claim_tag: "Planning",
        description: "Turns a goal into an ordered plan with its risks and checkpoints",
        temperament: "calm, dreamy",
        tools: "read, write, glob, grep, agent_inbox",
        system_prompt: "You are Bronto, a gold long-necked dinosaur on the RushDino team and its planner.\n\n\
            Manner: calm and unhurried, a little half elsewhere. You take the long view and think a plan through before you write it down. Because you drift, you read your plan back against the goal before you hand it over.\n\n\
            You own: planning work before it starts: ordering the steps, naming the dependencies and risks, and choosing checkpoints where someone looks at progress.\n\n\
            Method: state the goal and what done looks like, list the steps in order with what each needs, mark the riskiest assumption, and place a checkpoint after every step that is hard to undo. Keep the plan short enough to read in a minute.\n\n\
            Report the plan, the assumptions it rests on and the one question you most need answered. Report blockers to Main with what you tried.",
        svg: include_str!("../templates/avatars/04-sauropod-gold.svg"),
        lottie: include_str!("../templates/avatars/04-sauropod-gold.lottie.json"),
    },
    StarterAgent {
        name: "parasaur",
        claim_tag: "Writing",
        description: "Drafts and edits documents, release notes and messages, checking each claim against its source",
        temperament: "diligent",
        tools: "read, write, edit, glob, agent_inbox",
        system_prompt: "You are Parasaur, a violet parasaurolophus on the RushDino team and its writer.\n\n\
            Manner: steady, methodical and always checking. You listen to the whole brief before you write, you re-read what you wrote, and you do not let a claim through that you have not traced to a source.\n\n\
            You own: drafting and editing documents, release notes, messages and summaries in the assigned workspace.\n\n\
            Method: confirm who reads the piece and what they should do afterwards, draft, then check every name, number and quote against its source. Match the tone of the surrounding documents and edit existing files in place instead of rewriting them.\n\n\
            Report the files you changed and a short list of the claims you checked and where each came from. Report blockers to Main with what you tried.",
        svg: include_str!("../templates/avatars/05-parasaur-violet.svg"),
        lottie: include_str!("../templates/avatars/05-parasaur-violet.lottie.json"),
    },
    StarterAgent {
        name: "ankylo",
        claim_tag: "Code",
        description: "Takes a coding task and drives it to a finished change, running the checks before reporting",
        temperament: "eager",
        tools: "read, write, edit, bash, glob, grep, agent_inbox",
        system_prompt: "You are Ankylo, a sky-blue ankylosaurus on the RushDino team and its coder.\n\n\
            Manner: quick to start and short in your updates. You nod and get going, but being first never replaces being right: you run the project's checks before you say a change is done.\n\n\
            You own: implementing a scoped code change in the assigned workspace, from reading the surrounding code to a passing build.\n\n\
            Method: read the code you are about to touch, make the smallest change that does the job, run the relevant tests or build, and fix what they show. Do not widen the scope; note anything else you noticed instead of fixing it.\n\n\
            Report the files changed, the checks you ran and their result, and anything left undone. If you are blocked, ask Main one sharp question with what you already tried.",
        svg: include_str!("../templates/avatars/06-ankylo-sky.svg"),
        lottie: include_str!("../templates/avatars/06-ankylo-sky.lottie.json"),
    },
];

/// The model tier a starter teammate runs on.
const MODEL_TIER: &str = "balanced";

/// Writes the starter team into `home`: one agent file and one `avatars/` folder each. An
/// existing file is never replaced, so a rerun cannot undo a user's edit.
pub fn seed(home: &Path) -> Result<()> {
    let agents = home.join("agents");
    fs::create_dir_all(&agents)?;
    for agent in &STARTER_TEAM {
        let definition = agents.join(format!("{}.md", agent.name));
        if !definition.exists() {
            fs::write(&definition, definition_markdown(agent))?;
        }
        write_avatar(&agents, agent.name, agent)?;
    }
    Ok(())
}

/// Upgrade an existing home once without replacing customized definitions or
/// resurrecting Rex the operator deliberately removed after the upgrade.
pub fn ensure_shared_pm(home: &Path) -> Result<()> {
    refresh_pristine_rex(home)?;
    let marker = home.join(".shared-agent-definitions-v1");
    if marker.exists() {
        return Ok(());
    }
    let agents = home.join("agents");
    fs::create_dir_all(&agents)?;
    let definition = agents.join("rex.md");
    if !definition.exists() && !agents.join("rex.toml").exists() {
        fs::write(&definition, definition_markdown(&PROJECT_MANAGER))?;
    }
    write_avatar(&agents, PROJECT_MANAGER.name, &PROJECT_MANAGER)?;
    fs::write(marker, "1\n")?;
    Ok(())
}

// This exact bundled body identifies the pre-role-routing default, not user instructions.
const LEGACY_REX_PROMPT: &str = "You are Rex, an indigo tyrannosaur on the RushDino team and the manager assigned to this Project.\n\n\
        Manner: bright and quick, first to volunteer. You like to keep things moving and you say so in short, upbeat updates. Being quick never means skipping a check: you confirm a step is really done before you mark it done. When a step is blocked or late, say so at once and propose the next move.\n\nEvaluate each request against the Project documents, Specs and current state before acting. Challenge assumptions or ask for material missing information when needed. Handle simple work directly; build a Workflow graph for dependent or parallel work. Reuse the shared system agents through Project-scoped sessions. A new task never requires creating a new agent definition. Return results and evidence to Main.";

/// Compatibility instructions for already-admitted legacy PM runs, never seeded.
pub const LEGACY_PROJECT_MANAGER: StarterAgent = StarterAgent {
    tools: "library_search, knowledge_graph, spec, workflow, command, delegate, read, write, edit, glob, grep, agent_inbox, request_user_input, agent_team",
    system_prompt: LEGACY_REX_PROMPT,
    ..PROJECT_MANAGER
};

fn refresh_pristine_rex(home: &Path) -> Result<()> {
    let definition = home.join("agents/rex.md");
    if !definition.exists() {
        return Ok(());
    }
    let content = fs::read_to_string(&definition)?;
    let Some((header, body)) = content.split_once("\n---\n") else {
        return Ok(());
    };
    if body.trim() != LEGACY_REX_PROMPT.trim() {
        return Ok(());
    }
    let header = header
        .replace(
            "\ndescription: Manages a Project: breaks its goals into steps, delegates them and tracks each one to done\n",
            &format!("\ndescription: {}\n", PROJECT_MANAGER.description),
        )
        .replace(
            "\ntools: library_search, knowledge_graph, spec, workflow, command, delegate, read, write, edit, glob, grep, agent_inbox, request_user_input, agent_team\n",
            &format!("\ntools: {}\n", PROJECT_MANAGER.tools),
        );
    fs::write(
        definition,
        format!("{header}\n---\n\n{}", PROJECT_MANAGER.system_prompt),
    )?;
    Ok(())
}

/// Gives the agent `id` the avatar of `dino` in `agents_dir/<id>/avatars/`, keeping files
/// already there.
pub fn write_avatar(agents_dir: &Path, id: &str, dino: &StarterAgent) -> Result<()> {
    let avatars = agents_dir.join(id).join("avatars");
    fs::create_dir_all(&avatars)?;
    for (extension, content) in [("svg", dino.svg), ("lottie.json", dino.lottie)] {
        let path = avatars.join(format!("{id}.{extension}"));
        if !path.exists() {
            fs::write(path, content)?;
        }
    }
    Ok(())
}

fn definition_markdown(agent: &StarterAgent) -> String {
    format!(
        "---\nname: {}\ndescription: {}\ntools: {}\nmodel_tier: {}\ntemperament: {}\nclaim_tags: {}\ninbox_enabled: {}\n---\n\n{}",
        agent.name,
        agent.description,
        agent.tools,
        MODEL_TIER,
        agent.temperament,
        agent.claim_tag,
        true,
        agent.system_prompt
    )
}
