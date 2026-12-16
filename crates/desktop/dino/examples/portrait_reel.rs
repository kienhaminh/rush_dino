//! Write the gallery to stdout as 960x960 RGB24, 60 Hz. No flags reproduces
//! the Rive review order. Use --turn for one full turn or --live for the
//! extended desktop activities. --angles emits the static SVG model sheets.
//! Run from crates/desktop. See assets/mascot/README.md for the FFmpeg pipeline.
use rushdino_dino::{
    Species,
    portrait::{self, Appearance, Motion, State},
};
use std::io::{self, Write};
use std::time::Instant;

const TIMELINE: [(State, usize); 10] = [
    (State::Rest, 80),
    (State::Thinking, 118),
    (State::Reading, 107),
    (State::Writing, 110),
    (State::Focused, 96),
    (State::Waiting, 86),
    (State::Blocked, 91),
    (State::Done, 114),
    (State::Hello, 104),
    (State::Rest, 54),
];
const SIDE: usize = 240;
const WIDTH: usize = SIDE * 4;

fn main() -> io::Result<()> {
    let mut output = io::stdout().lock();
    let arg = std::env::args().nth(1);
    let turns = arg.as_deref() == Some("--turn");
    if arg.as_deref() == Some("--angles") {
        for species in Species::ALL {
            for angle in (0..360).step_by(15) {
                let pose = portrait::turn::Pose {
                    yaw: f64::from(angle),
                    ..Default::default()
                };
                writeln!(output, "{}", portrait::turn::render(species, pose))?;
            }
        }
        return Ok(());
    }
    let mut cell = vec![0; SIDE * SIDE * 4];
    let mut rgb = vec![0; WIDTH * WIDTH * 3];
    let mut motion = Motion::default();
    // Rive CLI advances on each of the initial background and state writes.
    motion.advance(State::Rest, 2. / 60., false);
    let mut timings = Vec::with_capacity(16 * 960);
    let timeline: &[(State, usize)] = match arg.as_deref() {
        None => &TIMELINE,
        Some("--turn") => &[(State::Rest, 600)],
        Some("--live") => &[
            (State::Rest, 120),
            (State::Hello, 120),
            (State::Thinking, 180),
            (State::Searching, 150),
            (State::Reading, 150),
            (State::Writing, 150),
            (State::Collaborating, 150),
            (State::Focused, 120),
            (State::Waiting, 120),
            (State::Blocked, 120),
            (State::Done, 150),
            (State::Rest, 90),
        ],
        _ => panic!("Expected --turn, --live or --angles"),
    };
    for &(state, count) in timeline {
        for step in 0..count {
            let frame = motion.advance(state, 1. / 60., false);
            for (i, species) in Species::ALL.into_iter().enumerate() {
                let start = Instant::now();
                cell.fill(0);
                if turns {
                    portrait::turn::draw(
                        Appearance::new(species),
                        step as f32 / 60.,
                        &mut cell,
                        SIDE as u32,
                    );
                } else {
                    portrait::draw(species, &frame, arg.is_none(), &mut cell, SIDE as u32);
                }
                timings.push(start.elapsed().as_micros());
                for (j, row) in cell.as_chunks::<{ SIDE * 4 }>().0.iter().enumerate() {
                    let offset = ((i / 4 * SIDE + j) * WIDTH + (i % 4) * SIDE) * 3;
                    for (pixel, out) in row
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(rgb[offset..].as_chunks_mut::<3>().0)
                    {
                        let alpha = 255 - u16::from(pixel[3]);
                        for (channel, background) in [246u16, 247, 254].into_iter().enumerate() {
                            out[channel] = pixel[channel]
                                .saturating_add(((background * alpha + 127) / 255) as u8);
                        }
                    }
                }
            }
            output.write_all(&rgb)?;
        }
    }
    timings.sort_unstable();
    eprintln!(
        "{} head renders at {SIDE}px, median {} us, p95 {} us",
        timings.len(),
        timings[timings.len() / 2],
        timings[timings.len() * 95 / 100]
    );
    Ok(())
}
