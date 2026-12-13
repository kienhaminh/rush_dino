import { Icon } from "./icons";
import { DownloadSoon, GitHubButton, GitHubMark, REPO_URL } from "./links";
import { BotAvatar, HARNESS, HarnessLogo, type BotId, type Harness, type Presence } from "./team";

export function Hero() {
  return (
    <section id="top" aria-labelledby="top-title" className="relative overflow-hidden">
      <Glow />
      <div className="relative mx-auto max-w-[1160px] px-5 pt-16 pb-20 text-center sm:px-8 sm:pt-24 sm:pb-24">
        <a
          href={REPO_URL}
          className="inline-flex items-center gap-2 rounded-full border border-hair2 bg-canvas py-1 pr-3 pl-2.5 text-[13px] font-medium text-fg-muted transition-colors hover:text-fg"
        >
          <GitHubMark className="size-3.5" />
          Open source under MIT
          <Icon name="arrow-right" size={13} />
        </a>
        <h1 id="top-title" className="title-hero mx-auto mt-7 max-w-[13ch]">
          Your coding agents, working as one team.
        </h1>
        <p className="lede mx-auto mt-6 max-w-[40rem] text-[1.125rem]">
          RushDino turns Claude Code, Codex, OpenCode and Antigravity into teammates you talk to in one chat. Tell Dino what
          you need. It splits the work and asks you only when a choice is yours.
        </p>
        <div className="mt-9 flex flex-wrap items-center justify-center gap-3">
          <GitHubButton />
          <DownloadSoon />
        </div>
        <p className="mt-5 text-[14px] text-fg-subtle">Runs on your Mac or on a server you own.</p>

        <Team />
      </div>
      <WorksWith />
    </section>
  );
}

function Glow() {
  return (
    <div aria-hidden className="pointer-events-none absolute inset-x-0 top-0 h-[900px]">
      <div className="absolute top-[-280px] left-1/2 h-[720px] w-[1100px] -translate-x-1/2 rounded-full bg-[radial-gradient(closest-side,var(--glow),transparent)]" />
      <div className="absolute top-[340px] left-[8%] h-[420px] w-[520px] rounded-full bg-[radial-gradient(closest-side,var(--glow-2),transparent)]" />
    </div>
  );
}

const AROUND: { bot: BotId; presence: Presence; size: number; place: string; delay: string }[] = [
  { bot: "anky", presence: "writing", size: 108, place: "left-[4%] top-[4%] lg:left-[9%]", delay: "0s" },
  { bot: "cera", presence: "reading", size: 92, place: "left-[8%] bottom-[0%] lg:left-[15%]", delay: "-2.2s" },
  { bot: "para", presence: "thinking", size: 96, place: "right-[5%] top-0 lg:right-[12%]", delay: "-4.1s" },
  { bot: "steg", presence: "done", size: 104, place: "right-[3%] bottom-[4%] lg:right-[8%]", delay: "-1.3s" },
];

/** The team around one finished piece of work, the way a result reaches you in the app. */
function Team() {
  return (
    <div className="relative mx-auto mt-14 max-w-[960px] sm:mt-16 lg:h-[380px]">
      {AROUND.map((b) => (
        <span key={b.bot} className={`float absolute hidden lg:block ${b.place}`} style={{ animationDelay: b.delay }}>
          <BotAvatar bot={b.bot} presence={b.presence} size={b.size} />
        </span>
      ))}

      <figure className="relative mx-auto w-[min(400px,100%)] rounded-[20px] bg-raised p-5 text-left shadow-float lg:absolute lg:top-1/2 lg:left-1/2 lg:-translate-x-1/2 lg:-translate-y-1/2">
        <figcaption className="sr-only">
          Dino reports back: Anky fixed the flaky checkout test in Claude Code, Cera reviewed it in Codex, and the pull request is
          ready.
        </figcaption>
        <div className="flex items-center gap-2.5">
          <BotAvatar bot="dino" presence="done" size={36} />
          <span className="flex-1">
            <span className="block text-[15px] font-semibold">Dino</span>
            <span className="block text-[12px] text-fg-subtle">Leads your team</span>
          </span>
          <span className="text-[12px] text-fg-subtle">4:02 PM</span>
        </div>
        <p className="mt-4 text-[15px] leading-[1.5]">
          The flaky checkout test is fixed. Anky found the race, and Cera ran the fix 50 times without a failure.
        </p>
        <ul className="mt-4 space-y-2">
          <Done bot="anky" harness="claude" task="Find and fix the flaky test" />
          <Done bot="cera" harness="codex" task="Review the fix" />
        </ul>
        <div className="mt-4 flex items-center gap-2 rounded-[12px] bg-item px-3 py-2.5 text-[14px]">
          <Icon name="git-pull-request" size={16} className="text-success" />
          <span className="flex-1 font-medium">#512 Make retries wait on the clock</span>
          <span className="text-[12px] text-fg-subtle">Ready</span>
        </div>
      </figure>

      {/* On phones the team sits in a row under the card instead of around it. */}
      <div className="mt-7 flex justify-center gap-3 lg:hidden" aria-hidden>
        {AROUND.map((b) => (
          <BotAvatar key={b.bot} bot={b.bot} presence={b.presence} size={48} />
        ))}
      </div>
    </div>
  );
}

function Done({ bot, harness, task }: { bot: BotId; harness: Harness; task: string }) {
  return (
    <li className="flex items-center gap-2.5 text-[14px]">
      <BotAvatar bot={bot} presence="done" size={22} />
      <span className="min-w-0 flex-1 truncate">{task}</span>
      <span className="flex shrink-0 items-center gap-1.5 text-[12px] text-fg-subtle">
        <HarnessLogo harness={harness} size={13} />
        {HARNESS[harness].name}
      </span>
      <Icon name="check" size={15} className="shrink-0 text-success" />
    </li>
  );
}

const AGENTS: Harness[] = ["claude", "codex", "opencode", "antigravity", "chatgpt"];

/** The coding agents a bot can run on. */
function WorksWith() {
  return (
    <div className="relative border-y border-hair">
      <div className="mx-auto flex max-w-[1160px] flex-col items-center gap-5 px-5 py-8 sm:px-8 lg:flex-row lg:gap-10">
        <p className="shrink-0 text-[14px] text-fg-muted">Runs on the coding agents you already pay for</p>
        <ul className="flex flex-1 flex-wrap items-center justify-center gap-x-8 gap-y-4 lg:justify-between">
          {AGENTS.map((h) => (
            <li key={h} className="flex items-center gap-2 text-[15px] font-semibold text-fg-muted">
              <HarnessLogo harness={h} size={20} />
              {HARNESS[h].name}
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
