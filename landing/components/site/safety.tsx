import { Icon, type IconName } from "./icons";

const POINTS: { icon: IconName; title: string; body: string }[] = [
  {
    icon: "shield-check",
    title: "A fence around every command",
    body: "Commands run in your system's sandbox, Seatbelt on macOS and Landlock on Linux. Connections go through a proxy that knows which sites each bot may use.",
  },
  {
    icon: "lock",
    title: "Your keys stay yours",
    body: "SSH keys, cloud credentials and browser profiles are out of reach. Pushes go through RushDino with your keys, and a bot that needs more asks once.",
  },
  {
    icon: "undo-2",
    title: "Undo any run",
    body: "RushDino saves a snapshot of the repository before a bot's first change, so you can roll the whole run back.",
  },
];

export function Safety() {
  return (
    <section id="safety" aria-labelledby="safety-title" className="border-t border-hair px-5 py-24 sm:px-8 sm:py-28">
      <div className="mx-auto grid max-w-[1160px] gap-12 lg:grid-cols-[minmax(0,0.85fr)_minmax(0,1.15fr)] lg:gap-20">
        <div>
          <h2 id="safety-title" className="title-section max-w-[12ch]">
            Safe to leave running.
          </h2>
          <p className="lede mt-5 max-w-[30rem]">
            Bots work on your machine, so RushDino decides what they can touch. You set the limits once and get asked only when a
            bot needs more.
          </p>
        </div>
        <ul className="divide-y divide-hair">
          {POINTS.map((p) => (
            <li key={p.title} className="flex gap-4 py-6 first:pt-0 last:pb-0">
              <span className="flex size-10 shrink-0 items-center justify-center rounded-[12px] bg-accent-surface text-accent-text">
                <Icon name={p.icon} size={20} />
              </span>
              <span>
                <span className="block text-[17px] font-semibold tracking-[-0.01em]">{p.title}</span>
                <span className="mt-1.5 block text-[15px] leading-[1.55] text-fg-muted">{p.body}</span>
              </span>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}
