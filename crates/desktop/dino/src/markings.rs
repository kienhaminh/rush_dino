//! A bot's cheek pattern follows the jaw on turns and survives changes of mood.
use crate::{
    model::{Palette, mix},
    render::Canvas,
};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Marking {
    #[default]
    Natural,
    Spots,
    Stripes,
    Petals,
}

pub(crate) fn draw(
    g: &mut Canvas,
    p: &Palette,
    [jaw, dy]: [f32; 2],
    [nose, span]: [f32; 2],
    turn: f32,
) {
    if g.marking == Marking::Natural || g.small {
        return;
    }
    let dark = mix(p.skin, p.dark, 0.68);
    let pale = mix(p.skin, 0xfff4d0, 0.75);
    for side in [-1., 1.] {
        // A turning snout eats into the far cheek. Compress the entire
        // motif and keep a gap from the projected nostril, even on Anky.
        let perspective = 1. + 0.15 * side * turn;
        let nostril = nose + side * span;
        let clearance = (jaw - nostril) * side + 25. * perspective;
        let scale = perspective * (0.9 - 0.036 * (10. - clearance).clamp(0., 10.));
        let x = nostril + side * clearance.max(4.5 + 4.5 * scale);
        let y = 66. + dy - 1.3 * side * turn;
        let dx = side * scale;
        match g.marking {
            Marking::Spots => {
                g.dot(dark, x, y + 1.5, 2.1 * scale, 1.8);
                g.dot(dark, x + 3.8 * dx, y - 1., 1.35 * scale, 1.25);
                g.dot(pale, x - 3.6 * dx, y - 0.7, 1.3 * scale, 1.2);
            }
            Marking::Stripes => {
                g.slanted(dark, [x, y + 1.], [1.5 * scale, 3.1 * scale], side * 35.);
                g.slanted(
                    dark,
                    [x + 4.5 * dx, y],
                    [1.2 * scale, 2.6 * scale],
                    side * 35.,
                );
            }
            Marking::Petals => {
                g.slanted(
                    pale,
                    [x - 1.3 * dx, y],
                    [1.55 * scale, 2.8 * scale],
                    -side * 26.,
                );
                g.slanted(
                    pale,
                    [x + 2. * dx, y - 0.4],
                    [1.45 * scale, 2.9 * scale],
                    side * 34.,
                );
            }
            Marking::Natural => unreachable!(),
        }
    }
}
