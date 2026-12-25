//! Export the standalone Rex turnaround study.
//! From crates/desktop, pass a yaw angle for a transparent SVG or --reel
//! for a ten-second sequence of SVGs, one per line at 60 fps.
//!
//! To export with librsvg and FFmpeg from a shell with pipefail enabled
//!
//! ```sh
//! cargo run --release --locked -p rushdino-dino --example rex_turn -- --reel |
//!   while IFS= read -r svg; do
//!     printf '%s' "$svg" | rsvg-convert -b '#f7f8fd' || exit 1
//!   done | ffmpeg -framerate 60 -f image2pipe -c:v png -i - -c:v libx264 -crf 13 \
//!     -vf 'scale=in_range=full:out_range=tv:out_color_matrix=bt709,format=yuv420p' \
//!     -colorspace bt709 -color_primaries bt709 -color_trc bt709 -movflags +faststart rex.mp4
//! ```
use rushdino_dino::{
    Species,
    portrait::turn::{self, Pose},
};

fn render(pose: Pose) -> String {
    turn::render(Species::Rex, pose)
}

const FPS: u32 = 60;
const FRAMES: u32 = turn::SECONDS as u32 * FPS;

fn frame_at(i: u32) -> Pose {
    turn::performance(Species::Rex, f64::from(i) / f64::from(FPS))
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_none() {
        return Err("Pass one or more yaw angles in degrees, or --reel".into());
    }
    for arg in args {
        if arg == "--reel" {
            for i in 0..FRAMES {
                println!("{}", render(frame_at(i)));
            }
        } else {
            let yaw = arg
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("Invalid yaw angle {arg}"))?;
            println!(
                "{}",
                render(Pose {
                    yaw,
                    ..Pose::default()
                })
            );
        }
    }
    Ok(())
}
