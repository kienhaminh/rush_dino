# Temperament

A temperament is one primary trait, plus at most one secondary trait that adds a single quirk. It sets the numbers for every layer of the loop. Pick from the table, or derive a new trait with the rule at the end.

## Choosing a trait

A trait belongs to the agent. It is assigned once, when the agent is created (`spawn_agents` requires `temperament`), stored on the agent, and never changes; the avatar draws that trait and never picks another. A different personality means a different agent. This section is how the trait is chosen at that moment, and for an older agent that has none.

- A trait the user states wins. Map their words to the table (Vietnamese and English names both work in the agent, the character file and the checker).
- Otherwise read the teammate's description and role, and take the trait its work implies. Cues, not rules:
  - accountant, compliance, security, on-call: nghiêm túc (stern) or khó tính (grumpy)
  - reviewer, tester, editor: khó tính, with chăm chỉ (diligent) as secondary
  - researcher, scout, analyst: tò mò (curious)
  - support, inbox, scheduler: chăm chỉ
  - designer, writer, brainstormer: phóng khoáng (free-spirited)
  - growth, outreach, host: hăng hái (eager) or tinh nghịch (mischievous)
  - night shift, batch jobs, archivist: điềm tĩnh (calm) or mơ màng (dreamy)
  - new, junior, apologetic: nhút nhát (shy)
- Blend rule: the primary trait owns rest face, tempo, spring and the checked bands. The secondary trait changes one layer only, for example "khó tính, chăm chỉ": grumpy rest face and few beats, but each beat lands on a steady rhythm.

## The traits

Each entry: feel; rest face; idle and gaze; beats; emotes; motion numbers. "Checked" lists the bands the anatomy check enforces as warnings (measured over the 120 frames).

**hăng hái - eager.** Bright, quick, wants to be first.
- Rest: brows slightly raised, wide smile, lids open, head up.
- Idle and gaze: fast small breath (period 40, 1.6%), glances toward the viewer, two quick blinks.
- Beats: hop-greet, double-take, wiggle lean-in, bounce-settle.
- Emotes: stars, hearts, "!".
- Numbers: brisk (beat every 12-18 frames); spring omega 0.7-0.8, zeta 0.25-0.45 (bouncy); big crouch anticipation; accessories flop to the 16 degree cap.
- Checked: meanSpeed 0.55-1.7, travelMax 14-45, beats 5-14, stillFraction 0-0.6, mouthCurve 0.1-1.

**khó tính - grumpy.** Hard to please, unimpressed.
- Rest: inner brow ends low (slope 10-35 degrees), flat or down-turned mouth, lids at 10-25%, head tilted 1-2 degrees back.
- Idle and gaze: shallow slow breath, a steady stare with occasional side-eye, at most two slow blinks, an exasperated sigh (body dips 3%).
- Beats: huff (nostril flare, head drop), tut-shake, side-eye, crisp turn-away.
- Emotes: anger mark, steam. No hearts.
- Numbers: few, stiff beats; spring omega 0.8-0.9, zeta 0.6-0.8 (snaps to a stop, barely overshoots); travel at most 24 px.
- Checked: meanSpeed 0.2-0.9, travelMax 0-24, beats 1-8, saccades 0-5, blinks 0-2, browSlope 8-60, mouthCurve -1-0.1.

**chăm chỉ - diligent.** Steady, methodical, always checking.
- Rest: level brows, small neutral-to-soft smile, lids open, upright.
- Idle and gaze: even breath (period 60), gaze scans left to right as if reading, small confirming nods.
- Beats: nod-confirm, scan, tick (three 2 degree nods a fixed interval apart), lean-in to look.
- Emotes: "!" when it finds something, a small sparkle when it finishes.
- Numbers: metronomic gaps between beats; spring omega 0.6-0.7, zeta 0.5; moderate amplitude.
- Checked: meanSpeed 0.3-0.95, beats 4-10, stillFraction 0.3-0.75, beatSpacingCv 0-0.55, saccades 1-9.

**phóng khoáng - free-spirited.** Loose, wandering, moves for the joy of it.
- Rest: relaxed lids (about 10%), broad easy smile, head tilted 3-5 degrees.
- Idle and gaze: big slow sway (3-4 degrees over 120 frames), gaze drifts up and away, slow blinks.
- Beats: sway-dance, stretch, lean-back laugh, crest toss, a long unhurried tilt.
- Emotes: notes, sparkles, swirls.
- Numbers: large sweeping moves at irregular gaps; spring omega 0.35-0.5, zeta 0.2-0.3 (floaty); soft in-out easing throughout.
- Checked: travelMax 16-50, headRotMax 4-14, stillFraction 0-0.55, beatSpacingCv 0.45-3.

**nhút nhát - shy.** Timid, tries not to be noticed.
- Rest: inner brow ends raised (worried), small mouth, head lowered, pupils pulled down and aside.
- Idle and gaze: shallow fast breath, frequent averted glances, frequent blinks.
- Beats: peek (lean in, retreat), flinch, fidget, half-hide (lids and head lower).
- Emotes: blush, sweat drop, an ellipsis.
- Numbers: small moves, fast recoil and slow return; spring omega 0.7, zeta 0.4; travel at most 15 px.
- Checked: travelMax 0-15, headRotMax 1-6.5, meanSpeed 0.1-0.55, saccades 4-16, blinks 2-8.

**điềm tĩnh - calm.** Unhurried, settled, hard to rattle.
- Rest: soft smile, level brows, lids about 10%.
- Idle and gaze: slow deep breath (period 120), steady gaze that shifts rarely and slowly, slow blinks.
- Beats: slow nod, slow tilt, exhale, a single unhurried look around.
- Emotes: few; a soft sparkle at most.
- Numbers: long holds; spring omega 0.3-0.4, zeta 0.7-0.9 (no overshoot); in-out easing.
- Checked: meanSpeed 0.1-0.55, travelMax 0-15, headRotMax 0.5-6, stillFraction 0.5-1, beats 1-6, saccades 0-4, blinks 0-3.

**mơ màng - dreamy.** Half elsewhere.
- Rest: lids about 40%, soft small smile, pupils drifting up and left.
- Idle and gaze: slow sway, unfocused gaze, long slow blinks.
- Beats: yawn, doze nod and jolt awake, a nose bubble, a long stare-off.
- Emotes: Z, a bubble, a cloud.
- Numbers: floaty; spring omega 0.3-0.4, zeta 0.4; lids sit half closed for a fifth or more of the loop.
- Checked: meanSpeed 0.1-0.5, stillFraction 0.5-1, saccades 0-3, halfLidFraction 0.15-1.

**tinh nghịch - mischievous.** Up to something.
- Rest: one brow up and one down, an off-centre smirk, head tilted 3 degrees.
- Idle and gaze: quick sideways glances, a sly double blink, stifled snicker shakes.
- Beats: sideways glance, snicker shake, sneak lean, wink (one lid closes alone), tongue poke.
- Emotes: a lightbulb "!", a sweat drop, stars.
- Numbers: sharp and quick; spring omega 0.8, zeta 0.3.
- Checked: meanSpeed 0.45-1.5, beats 6-14, saccades 5-16, stillFraction 0-0.55, mouthCurve 0.1-1.

**tò mò - curious.** Looks at everything.
- Rest: one brow raised and the other resting (never a single brow: it looks like one is missing), pupils large, head tilted 3 degrees toward the interest.
- Idle and gaze: frequent scanning glances, sniffing, two blinks.
- Beats: tilt-look, accessory perk, sniff, lean-in, scan low to high.
- Emotes: "?" then "!".
- Numbers: medium tempo, stop-and-look holds; spring omega 0.6, zeta 0.4.
- Checked: meanSpeed 0.25-0.95, beats 5-12, saccades 6-16, gazeRange 6-24.

**nghiêm túc - stern.** Serious, formal, economical.
- Rest: brows level or slightly lowered (0-15 degrees), a line of a mouth, lids about 10-15%, upright, unblinking.
- Idle and gaze: barely any breath, a fixed gaze, at most two blinks.
- Beats: firm nod, slow turn, a crisp stop.
- Emotes: almost none; a single "!" at most.
- Numbers: high damping, hard ease-out stops; spring omega 0.8, zeta 0.8; travel at most 18 px.
- Checked: meanSpeed 0.15-0.7, travelMax 0-18, beats 1-6, saccades 0-4, blinks 0-2, mouthCurve -1-0.1.

## Reading the dials

`--metrics` prints them: `headRotMax` (largest head tilt in degrees), `travelMax` (largest head travel in px), `meanSpeed` (head px per frame), `stillFraction` (share of frames nearly at rest), `beats` and `beatSpacingCv` (count and irregularity of head movements), `saccades` and `gazeRange` (quick pupil moves and their reach), `blinks`, `halfLidFraction` (share of frames with lids half closed), `browSlope` (positive means inner ends lower), `mouthCurve` (positive means a smile).

## A trait that is not in the table

Choose the closest trait for its rest face and spring, then declare your own bands in the character file as `temperament.bands`, for example `{"meanSpeed": [0.05, 0.2], "travelMax": [0, 8]}`. An unknown trait name with no bands only earns a warning that motion could not be checked; declare bands so it is checked.

## Reference avatars

Six drawings anchor the table: Rex and Ankylosaurus are eager, Stego curious, Parasaur diligent, Sauropod calm and dreamy. Triceratops glares and smiles at once, so it is a "cute-angry" design that matches no trait; it is a body and motion example, not a temperament example. Bands for grumpy, free-spirited, shy, mischievous and stern are reasoned from the same dials, not measured on a finished avatar, so treat a borderline warning on them as a prompt to look, not proof.
