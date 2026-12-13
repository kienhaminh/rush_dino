import { Icon } from "./icons";
import { DownloadSoon, GitHubButton, GitHubMark, REPO_URL } from "./links";
import { HARNESS, HarnessLogo, type Harness } from "./team";
import { TeamStage } from "./team-stage";

export function Hero() {
  return (
    <section id="top" aria-labelledby="top-title" className="relative overflow-hidden">
      <Backdrop />
      <div className="relative mx-auto max-w-[1160px] px-5 pt-14 pb-20 text-center sm:px-8 sm:pt-20 sm:pb-24">
        <a
          href={REPO_URL}
          className="inline-flex items-center gap-2 rounded-full border border-hair2 bg-canvas py-1 pr-3 pl-2.5 text-[13px] font-medium text-fg-muted transition-colors hover:text-fg"
        >
          <GitHubMark className="size-3.5" />
          Open source under MIT
          <Icon name="arrow-right" size={13} />
        </a>
        <h1 id="top-title" className="title-hero mx-auto mt-7 max-w-[13ch] sm:max-w-none">
          Your coding agents, <br className="hidden sm:block" />
          working as <span className="text-gradient">one team.</span>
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

        <TeamStage />
      </div>
      <WorksWith />
    </section>
  );
}

/** Slow indigo light over a faint dot grid. */
function Backdrop() {
  return (
    <div aria-hidden className="pointer-events-none absolute inset-0 overflow-hidden">
      <div className="hero-grid absolute inset-x-0 top-0 h-[1100px]" />
      <div className="aurora aurora-a" />
      <div className="aurora aurora-b" />
      <div className="aurora aurora-c" />
    </div>
  );
}

const AGENTS: Harness[] = ["claude", "codex", "opencode", "antigravity", "chatgpt"];

/** The coding agents a bot can run on, drifting past. Two identical halves make the loop seamless. */
function WorksWith() {
  const half = [...AGENTS, ...AGENTS];
  return (
    <div className="relative border-y border-hair bg-[color-mix(in_srgb,var(--canvas)_70%,transparent)]">
      <div className="mx-auto flex max-w-[1160px] flex-col items-center gap-5 px-5 py-8 sm:px-8 lg:flex-row lg:gap-10">
        <p className="shrink-0 text-[14px] text-fg-muted">Runs on the coding agents you already pay for</p>
        <div className="marquee relative w-full min-w-0 flex-1 overflow-hidden">
          <ul className="marquee-track flex w-max items-center">
            {[...half, ...half].map((h, i) => (
              <li
                key={i}
                aria-hidden={i >= AGENTS.length || undefined}
                className={`flex items-center gap-2 pr-14 text-[15px] font-semibold whitespace-nowrap text-fg-muted ${i >= AGENTS.length ? "marquee-copy" : ""}`}
              >
                <HarnessLogo harness={h} size={20} />
                {HARNESS[h].name}
              </li>
            ))}
          </ul>
        </div>
      </div>
    </div>
  );
}
