//! Crests, feathers and sails in the model sheets' 314-unit coordinate system.
use super::svg::{Art, curve, ease, mix, sample};
use crate::Species;

pub(super) fn draw(art: &mut Art, species: Species, a: f64, front: bool, dir: f64) {
    match (species, front) {
        (Species::Parasaurolophus, true) => arch(art, a),
        (Species::Oviraptor, true) => casque(art, a),
        (Species::Corythosaurus, true) => helmet(art, a),
        (Species::Spinosaurus, false) => sail(art, a),
        (Species::Dilophosaurus, true) => {
            twin(art, a, false);
            twin(art, a, true);
        }
        (Species::Raptor | Species::Therizinosaurus, _) => {
            feathers(art, a, dir, front, species == Species::Raptor);
        }
        _ => {}
    }
}

// Match each cubic handle to its counterpart in the five distinct views.
fn track(a: f64, [f, q, s, t, b]: [f64; 5]) -> f64 {
    sample(a, &[(0., f), (45., q), (90., s), (135., t), (180., b)])
}

fn contour<const N: usize>(a: f64, views: &[[[i16; 2]; N]; 5]) -> String {
    interpolate(a, &[0., 45., 90., 135., 180.], views)
}

fn interpolate<const N: usize, const K: usize>(
    a: f64,
    angles: &[f64; K],
    views: &[[[i16; 2]; N]; K],
) -> String {
    let points: [[f64; 2]; N] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let keys: [_; K] = std::array::from_fn(|k| (angles[k], f64::from(views[k][i][j])));
            sample(a, &keys)
        })
    });
    curve(&points)
}

fn contact(art: &mut Art, path: &str, color: &str, opacity: f64) {
    art.group("translate(0 4)", opacity);
    art.fill(path, color);
    art.close();
}

fn arch(art: &mut Art, a: f64) {
    let q = |v| track(a, v);
    #[rustfmt::skip]
    let outline = contour(a, &[
        [[157,17], [195,17],[221,53],[203,85], [179,127],[171,153],[171,195],
         [164,192],[150,192],[143,195], [143,174],[141,157],[136,140],
         [131,123],[123,106],[111,85], [102,69],[104,52],[113,39], [122,26],[138,17],[157,17]],
        [[83,21], [137,21],[212,57],[226,117], [232,141],[233,174],[237,194],
         [230,190],[222,190],[216,193], [210,131],[192,90],[132,99],
         [116,101],[103,106],[94,115], [98,95],[74,72],[47,92], [6,114],[-20,33],[83,21]],
        [[79,25], [146,25],[231,65],[245,130], [251,157],[248,178],[252,194],
         [249,192],[246,192],[244,192], [241,119],[219,90],[143,101],
         [130,103],[119,111],[110,118], [114,92],[72,72],[38,94], [-9,121],[-18,32],[79,25]],
        [[91,23], [156,23],[219,72],[232,133], [234,141],[235,148],[236,154],
         [228,113],[167,104],[115,147], [106,155],[89,153],[89,143],
         [89,123],[79,100],[63,104], [36,114],[19,105],[17,86], [13,52],[49,23],[91,23]],
        [[157,17], [195,17],[225,53],[207,85], [188,132],[187,161],[181,201],
         [179,216],[169,222],[157,222], [145,222],[135,216],[133,201],
         [127,161],[126,132],[107,85], [98,69],[101,52],[111,39], [121,26],[138,17],[157,17]],
    ]);
    let x = q([157., 82., 64., 84., 157.]);
    let purple = art.radial(x, 16., 180., "0:d69cff 30:ae72df 63:9156bd 100:65338e");
    contact(art, &outline, "#421b73", 0.13);
    art.fill(&outline, &purple);
    art.clip(&outline);
    let shade = art.radial(x, 120., 92., "0:381561:0.8 45:381561:0.5 100:381561:0");
    art.group("", a.to_radians().sin());
    art.fill(&outline, &shade);
    art.close();
    let side = q([157., 230., 250., 230., 157.]);
    let root = art.radial(side, 180., 139., "0:d9a5fa 66:bc87e4:0.7 100:ac6cd6:0");
    art.group("", 1. - ease(a, 81., 146.));
    art.fill(&outline, &root);
    art.close();
    let band = art.linear(36., 125., "0:69349e 100:562a84");
    for (cx, cy, rx, ry, angle) in [
        (
            q([157., 109., 122., 142., 157.]),
            q([49., 44., 49., 51., 51.]),
            q([26., 27., 23., 21., 27.]),
            q([10., 12., 12., 13., 12.]),
            q([0., -19., -24., -42., 0.]),
        ),
        (
            q([157., 150., 164., 181., 157.]),
            q([76., 61., 62., 77., 91.]),
            q([20., 24., 18., 15., 23.]),
            q([9., 11., 10., 11., 12.]),
            q([0., -14., -22., -38., 0.]),
        ),
        (
            q([157., 185., 197., 207., 157.]),
            q([101., 81., 81., 95., 142.]),
            q([15., 17., 12., 10., 19.]),
            q([6., 7., 6., 8., 11.]),
            q([0., -3., -9., -28., 0.]),
        ),
    ] {
        art.group(
            &format!("translate({cx:.2} {cy:.2}) rotate({angle:.2}) scale({rx:.3} {ry:.3})"),
            1.,
        );
        art.fill(
            "M-1 .64C-1 -1.55 1 -1.55 1 .64C1 1.5 .66 .51 0 .51C-.66 .51 -1 1.5 -1 .64Z",
            &band,
        );
        art.close();
    }
    art.oval(
        [q([157., 65., 51., 76., 157.]), q([28., 30., 37., 34., 28.])],
        [20., 5.],
        -17. * a.to_radians().sin(),
        "#fbe6ff",
        0.52,
    );
    art.close();
}

fn casque(art: &mut Art, a: f64) {
    #[rustfmt::skip]
    let shell = contour(a, &[
        [[157,17], [205,17],[199,72],[208,87], [187,88],[188,83],[163,145],
         [160,153],[154,153],[151,145], [126,83],[127,88],[106,87], [115,72],[109,17],[157,17]],
        [[153,19], [219,19],[249,90],[221,145], [217,151],[214,151],[211,145],
         [200,122],[187,105],[171,95], [141,75],[90,77],[54,130], [58,78],[104,19],[153,19]],
        [[147,19], [217,19],[247,73],[235,150], [225,129],[210,111],[190,99],
         [155,77],[115,79],[85,99], [53,120],[33,163],[34,129], [36,84],[93,19],[147,19]],
        [[148,19], [201,19],[234,57],[236,124], [211,84],[162,73],[122,94],
         [104,103],[83,124],[68,144], [59,156],[51,142],[51,122], [51,72],[92,19],[148,19]],
        [[157,11], [222,11],[204,66],[213,90], [199,79],[196,98],[174,155],
         [166,177],[148,177],[140,155], [118,98],[115,79],[101,90], [110,66],[92,11],[157,11]],
    ]);
    let q = |v| track(a, v);
    let x = q([157., 184., 188., 127., 157.]);
    let orange = art.radial(x, 20., 144., "0:ffceb4 24:ffad85 78:f78950 100:de6733");
    contact(art, &shell, "#be5d22", 0.13);
    art.fill(&shell, &orange);
    art.clip(&shell);
    let dark = art.linear(45., 105., "0:c9552c:0.45 60:ca5627:0.55 100:bf4b1a:0.28");
    #[rustfmt::skip]
    let mut inner = contour(a, &[
        [[103,130],[114,9],[126,45],[157,170],[188,45],[200,9],[211,130]],
        [[44,123],[100,19],[177,48],[215,165],[239,113],[230,86],[240,68]],
        [[33,143],[75,36],[172,25],[230,146],[233,145],[237,140],[249,135]],
        [[48,90],[49,131],[57,142],[64,160],[100,40],[197,29],[244,135]],
        [[98,120],[107,9],[115,18],[157,209],[199,18],[207,9],[216,120]],
    ]);
    inner.pop();
    inner.push_str("V240H0Z");
    art.fill(&inner, &dark);
    art.oval(
        [
            q([157., 184., 185., 116., 157.]),
            q([41., 42., 39., 37., 36.]),
        ],
        [q([14., 25., 26., 19., 16.]), q([17., 8., 7., 4., 17.])],
        q([0., 31., 29., -25., 0.]),
        "#fff3ee",
        0.46,
    );
    art.close();
}

fn helmet(art: &mut Art, a: f64) {
    let q = |v| track(a, v);
    #[rustfmt::skip]
    let shell = contour(a, &[
        [[157,8], [222,8],[206,78],[231,112], [213,94],[204,84],[157,83],
         [110,84],[101,94],[83,112], [108,78],[92,8],[157,8]],
        [[141,8], [220,8],[196,71],[227,116], [210,100],[191,87],[150,87],
         [97,86],[79,137],[63,154], [24,104],[73,8],[141,8]],
        [[128,8], [210,8],[199,91],[222,113], [207,100],[174,86],[146,89],
         [91,95],[78,148],[56,165], [3,138],[32,8],[128,8]],
        [[143,8], [183,8],[203,40],[207,97], [159,88],[142,137],[121,162],
         [108,178],[83,181],[68,146], [40,82],[82,8],[143,8]],
        [[157,5], [212,5],[202,57],[208,90], [188,135],[185,174],[157,174],
         [129,174],[126,135],[106,90], [112,57],[102,5],[157,5]],
    ]);
    let x = q([157., 120., 108., 116., 157.]);
    let copper = art.radial(x, 18., 142., "0:f1b68a 30:ce8156 68:a65432 100:7b381d");
    contact(art, &shell, "#37204b", 0.19);
    art.fill(&shell, &copper);
    art.clip(&shell);
    let gold = art.linear(28., 102., "0:ffe58b 100:e49039");
    #[rustfmt::skip]
    let band = contour(a, &[
        [[107,81], [115,10],[199,10],[207,81], [188,28],[126,28],[107,81]],
        [[77,115], [75,15],[178,1],[204,70], [169,20],[92,34],[77,115]],
        [[69,126], [65,16],[178,4],[204,80], [169,20],[80,43],[69,126]],
        [[111,148], [86,36],[186,-9],[206,70], [183,19],[112,63],[111,148]],
        [[132,141], [130,60],[114,28],[102,34], [111,67],[122,73],[132,141]],
    ]);
    art.fill(&band, &gold);
    let back = ease(a, 134., 180.);
    art.group(
        &format!("translate({:.2} 0) scale(-1 1)", 314. + 65. * (1. - back)),
        1.,
    );
    art.fill(
        "M132 141C130 60 114 28 102 34C111 67 122 73 132 141Z",
        &gold,
    );
    art.close();
    art.oval(
        [
            q([157., 119., 100., 116., 157.]),
            q([17., 21., 25., 25., 17.]),
        ],
        [20., 6.],
        -24. * a.to_radians().sin(),
        "#fff3ed",
        0.48,
    );
    art.close();
}

fn sail(art: &mut Art, a: f64) {
    let q = |v| track(a, v);
    let fin = art.linear(32., 143., "0:718ef2 15:466fd0 57:3159ac 100:1c296e");
    let cyan = art.linear(41., 90., "0:9af5f5 80:62c9d7 100:48b4cf");
    let side = a.to_radians().sin();
    // The sail wraps around the nape. The two outer lobes tuck behind
    // their neighbours in profile, with the skull masking all five bases.
    for sign in [-1., 1.] {
        let x = q([157., 119., 88., 120., 157.]) + sign * q([63., 59., 35., 58., 70.]);
        art.oval([x, 151. + 19. * side], [37., 42.], 0., &fin, 1.);
    }
    let lobes = [
        (
            q([201., 157., 127., 166., 204.]),
            q([102., 93., 96., 104., 106.]),
            46. - 4. * side,
            46.,
            q([33., 6., -17., 14., 25.]),
            1. - ease(a, 48., 87.) * ease(a, 132., 93.),
        ),
        (
            q([157., 122., 106., 118., 157.]),
            q([80., 82., 91., 89., 81.]),
            49. - 10. * side,
            49.,
            -26. * side,
            1.,
        ),
        (
            q([113., 83., 68., 83., 110.]),
            q([102., 103., 119., 125., 106.]),
            46. - 4. * side,
            46.,
            q([-33., -42., -53., -43., -25.]),
            1.,
        ),
    ];
    for (x, y, rx, ry, _, _) in lobes {
        art.oval([x, y], [rx, ry], 0., &fin, 1.);
        art.oval([x, y - 2.], [rx - 2., ry - 1.], 0., "#a4c5ff", 0.16 * side);
        art.oval([x, y + 2.], [rx - 2., ry - 1.], 0., &fin, 1.);
    }
    for (x, y, _, _, tilt, scale) in lobes {
        art.group(
            &format!(
                "translate({x:.2} {y:.2}) rotate({tilt:.2}) scale({:.3} 1)",
                scale.max(0.001)
            ),
            scale,
        );
        art.fill("M-12 -30C-13 -42 13 -42 12 -30L8 38H-8Z", &cyan);
        art.close();
    }
}

// Both blades share a profile. On the far side the projected span narrows,
// then opens out on the other side of the skull before the rear view.
fn twin(art: &mut Art, a: f64, near: bool) {
    let q = |v| track(a, v);
    let left = if near {
        q([73., 33., 27., 94., 178.])
    } else {
        q([73., 83., 98., 166., 178.])
    };
    let right = if near {
        q([157., 205., 207., 230., 234.])
    } else {
        q([157., 174., 179., 275., 234.])
    };
    if !near {
        art.group("translate(314 0) scale(-1 1)", 1.);
    }
    let red = art.linear(24., 146., "0:fa8c8a 33:f25a3a 100:c03826");
    let shade = art.linear(42., 124., "0:ae3425 42:e84c28 100:972317");
    let amber = art.linear(60., 98., "0:ff9127 50:ff9924 100:fb5713");
    #[rustfmt::skip]
    let mut blades = [
        [[73,109], [69,97],[92,62],[108,35], [124,8],[157,25],[157,165],
         [142,126],[109,84],[82,118], [77,115],[74,113],[73,109]],
        [[33,123], [34,102],[83,27],[123,29], [176,31],[186,81],[205,157],
         [169,102],[106,96],[44,121], [38,124],[33,128],[33,123]],
        [[27,136], [26,116],[72,29],[119,32], [173,35],[199,80],[207,144],
         [177,101],[90,106],[38,135], [32,138],[27,142],[27,136]],
        [[94,153], [99,118],[131,36],[184,40], [236,43],[229,97],[230,146],
         [204,100],[145,106],[102,148], [98,152],[95,156],[94,153]],
        [[178,193], [162,86],[164,8],[193,22], [216,29],[238,80],[234,98],
         [234,109],[199,101],[179,178], [179,182],[178,188],[178,193]],
    ];
    // Between the symmetric end poses the far blade turns edge-on.
    if !near {
        #[rustfmt::skip]
        let far = [
            [[105,155], [90,108],[72,48],[112,28], [137,17],[165,36],[174,82],
             [151,94],[115,139],[108,153], [106,155],[105,156],[105,155]],
            [[99,146], [99,101],[84,46],[128,36], [151,30],[173,46],[179,73],
             [149,105],[121,128],[103,143], [102,144],[100,147],[99,146]],
            [[166,100], [165,60],[169,29],[197,31], [250,32],[271,97],[275,151],
             [272,156],[265,137],[258,191], [231,128],[203,101],[166,100]],
        ];
        blades[1..4].copy_from_slice(&far);
    }
    let blade = contour(a, &blades);
    if near {
        let support = art.linear(90., 102., "0:80211b 100:be3a24");
        #[rustfmt::skip]
        let foot = contour(a, &[
            [[82,118], [83,117],[83,117],[82,118], [108,87],[140,127],[157,165], [151,93],[111,70],[82,118]],
            [[43,121], [86,121],[37,152],[39,183], [75,116],[130,104],[184,129], [137,70],[90,86],[43,121]],
            [[35,132], [67,130],[35,152],[42,196], [62,121],[128,107],[184,119], [148,73],[56,84],[35,132]],
            [[102,141], [115,141],[92,166],[91,202], [123,144],[162,121],[190,117], [149,91],[117,111],[102,141]],
            [[178,193], [178,193],[178,193],[178,193], [185,145],[202,115],[228,100], [184,49],[174,154],[178,193]],
        ]);
        art.group("", ease(a, 0., 18.) * ease(a, 180., 152.));
        art.fill(&foot, &support);
        art.close();
    }
    art.fill(&blade, &red);
    art.clip(&blade);
    let x = if near {
        q([123., 123., 119., 184., 193.])
    } else {
        q([123., 123., 132., 215., 193.])
    };
    let y = q([25., 29., 32., 40., 22.]);
    art.group(
        &format!("translate({:.2} 14)", q([-6., -9., -6., -5., 8.])),
        1.,
    );
    art.fill(&blade, &shade);
    art.close();
    for t in [0.2, 0.37, 0.54, 0.71] {
        let u = mix(left, right, t);
        let v = u + q([15., 23., 23., 23., -6.]);
        let w = mix(v, u, 0.15);
        art.group("", 0.16);
        art.fill(
            &curve(&[
                [u, y + 10.],
                [v, 66.],
                [w, 108.],
                [v, 126.],
                [v + 2., 89.],
                [w + 2., 60.],
                [u, y + 10.],
            ]),
            "#80170d",
        );
        art.close();
    }
    #[rustfmt::skip]
    let mut stripes = [
        [[71,111], [72,63],[119,39],[150,150], [120,84],[87,82],[71,111]],
        [[32,121], [58,54],[134,68],[175,123], [122,88],[53,92],[32,121]],
        [[25,138], [39,65],[131,69],[181,115], [123,93],[50,100],[25,138]],
        [[94,153], [103,82],[185,55],[225,134], [181,84],[103,123],[94,153]],
        [[178,175], [174,62],[216,39],[235,98], [218,65],[188,115],[178,175]],
    ];
    if !near {
        #[rustfmt::skip]
        let far = [
            [[109,144], [126,77],[150,59],[170,63], [139,94],[126,114],[109,144]],
            [[104,137], [151,67],[153,58],[174,65], [146,88],[112,119],[104,137]],
            [[188,95], [215,55],[267,91],[275,146], [254,102],[228,96],[188,95]],
        ];
        stripes[1..4].copy_from_slice(&far);
    }
    art.fill(&contour(a, &stripes), &amber);
    art.oval(
        [x + q([9., 24., 25., -24., -10.]), y + 13.],
        [q([11., 14., 15., 14., 10.]), 3.9],
        q([55., 28., 23., -22., -55.]),
        "#ffd4d1",
        0.63,
    );
    art.close();
    if !near {
        art.close();
    }
}

// The fold and edge stripe follow the same cubic as each feather.
fn leaf(art: &mut Art, raptor: bool, tip: [f64; 2], crown: [f64; 2], root: [f64; 2], rise: f64) {
    let [x, y] = tip;
    let [cx, cy] = crown;
    let [bx, by] = root;
    let u = cx - x;
    let v = bx - cx;
    let outer = [
        [x, y],
        [x + 0.25 * u, cy + 0.32 * (y - cy)],
        [cx - u * 0.5, cy],
        [cx, cy],
        [cx + 0.72 * v, cy],
        [bx - 0.16 * v, cy + 0.4 * (by - cy)],
        [bx, by],
    ];
    let mut under = outer;
    under[1] = [x + 0.65 * u, y - rise];
    under[2] = [cx - u * 0.24, cy + 0.62 * (y - cy)];
    under[3] = [cx, cy + 0.62 * (y - cy)];
    under[4] = [cx + v * 0.4, cy + 0.62 * (y - cy)];
    under[5] = [bx - v * 0.25, by - rise * 0.25];
    let strip = |start, end| {
        let mut band = [[0.; 2]; 13];
        for i in 0..7 {
            for j in 0..2 {
                band[i][j] = mix(outer[i][j], under[i][j], start);
                band[12 - i][j] = mix(outer[i][j], under[i][j], end);
            }
        }
        curve(&band)
    };
    let color = if raptor {
        "0:fa4c91 47:bc165d 100:650731"
    } else {
        "0:c7da35 43:91ae17 100:3b5507"
    };
    let base = art.linear(cy, by.max(y) - cy, color);
    art.fill(&strip(0., 1.), &base);
    if raptor {
        art.group("", 0.44);
        art.fill(&strip(0.32, 0.39), "#811044");
        art.fill(&strip(0.91, 1.), "#520329");
        art.fill(&strip(0., 0.11), "#ff80b6");
        art.close();
    } else {
        let gold = art.linear(cy, by.max(y) - cy, "0:e7e501 100:fff218");
        art.fill(&strip(0.36, 0.65), &gold);
        art.fill(&strip(0.09, 0.13), "#849b0d");
    }
}

fn feathers(art: &mut Art, a: f64, dir: f64, front: bool, raptor: bool) {
    if front && a <= 116. {
        return;
    }
    let q = |v| track(a, v);
    let rear = ease(a, 116., 180.);
    let x = q([157., 133., 130., 144., 157.]);
    if front {
        // Only the portion rooted on the nape comes around the silhouette.
        let y = 70. + rear * 120.;
        let reveal = curve(&[
            [x - 58., 64.],
            [x - 20., 75.],
            [x - 13., y - 46. * rear],
            [x, y],
            [x + 13., y - 46. * rear],
            [x + 20., 75.],
            [x + 58., 64.],
            [x + 61., 33.],
            [x - 61., 33.],
            [x - 58., 64.],
        ]);
        art.clip(&reveal);
    }
    if raptor && !front {
        leaf(
            art,
            true,
            [
                q([157. - 90. * dir, 24., 21., 29., 157.]),
                q([130., 151., 160., 177., 178.]),
            ],
            [
                q([157. - 37. * dir, 89., 78., 102., 157.]),
                q([86., 87., 92., 91., 92.]),
            ],
            [
                q([157. + 8. * dir, 116., 133., 142., 157.]),
                q([117., 128., 128., 137., 180.]),
            ],
            31.,
        );
    }
    // Join the two vanes with a dark crease beneath the central plume.
    let seam = art.linear(
        55.,
        110.,
        if raptor {
            "0:8d0b4d 100:85093c"
        } else {
            "0:54760b 100:708309"
        },
    );
    let cx = if raptor {
        q([157., 127., 122., 141., 157.])
    } else {
        157.
    };
    let w = if raptor {
        19. + 23. * rear
    } else {
        32. + 10. * rear
    };
    let y = 110. + 80. * rear;
    art.fill(
        &curve(&[
            [cx - w, 68.],
            [cx - w * 0.7, 73.],
            [cx - 10., y - 37.],
            [cx, y],
            [cx + 10., y - 37.],
            [cx + w * 0.7, 73.],
            [cx + w, 68.],
            [cx + 15., 55.],
            [cx - 15., 55.],
            [cx - w, 68.],
        ]),
        &seam,
    );
    side_feathers(art, a, dir, raptor);
    forelock(art, a, dir, raptor, rear);
    if front {
        art.close();
    }
}

fn side_feathers(art: &mut Art, a: f64, dir: f64, raptor: bool) {
    let reverse = dir < 0.;
    let q = |v| track(a, v);
    let by = q([110., 112., 112., 124., 190.]);
    for near in [false, true] {
        let left = near != reverse;
        let (tx, ty, cx, cy, bx) = if raptor {
            if left {
                (58., 96., 116., 51., 178.)
            } else {
                (157., 100., 157., 71., 157.)
            }
        } else if left {
            (52., 116., 112., 48., 164.)
        } else {
            (263., 113., 215., 62., 176.)
        };
        let reflect = |v| if reverse { 314. - v } else { v };
        let tip = if near {
            q([reflect(tx), 6., 2., 12., 67.])
        } else {
            q([
                reflect(tx),
                if raptor { 162. } else { 232. },
                if raptor { 147. } else { 228. },
                if raptor { 177. } else { 223. },
                247.,
            ])
        };
        let center = if near {
            q([reflect(cx), 86., 75., 91., 108.])
        } else {
            q([
                reflect(cx),
                if raptor { 142. } else { 194. },
                if raptor { 132. } else { 197. },
                if raptor { 158. } else { 195. },
                206.,
            ])
        };
        leaf(
            art,
            raptor,
            [
                tip,
                if raptor {
                    q([ty, 110., 117., 122., 97.])
                } else if near {
                    q([ty, 143., 157., 167., 111.])
                } else {
                    q([ty, 109., 123., 120., 111.])
                },
            ],
            [
                center,
                if near {
                    q([cy, 54., 58., 59., 60.])
                } else {
                    q([cy, 77., 83., 80., 60.])
                },
            ],
            [q([reflect(bx), 143., 144., 158., 157.]), by],
            if raptor { 18. } else { 34. },
        );
    }
}

fn forelock(art: &mut Art, a: f64, dir: f64, raptor: bool, rear: f64) {
    let reverse = dir < 0.;
    let q = |v| track(a, v);
    let top = if raptor {
        "0:ff5895 34:d4216c 100:760939"
    } else {
        "0:d0dc45 47:9fb71d 100:5d7410"
    };
    let paint = art.linear(17., 90., top);
    #[rustfmt::skip]
    let mut views = if raptor { [
        [[165,116], [158,62],[126,27],[91,33], [110,18],[147,17],[173,34], [198,50],[206,80],[206,110], [194,110],[176,113],[165,116]],
        [[115,112], [102,73],[70,34],[38,44], [60,22],[112,18],[144,42], [168,60],[182,86],[180,105], [153,107],[137,110],[115,112]],
        [[113,112], [93,66],[55,38],[24,44], [46,25],[96,19],[132,45], [155,61],[165,83],[166,107], [149,110],[126,109],[113,112]],
        [[125,115], [106,74],[67,37],[37,44], [62,20],[115,21],[149,47], [172,64],[186,91],[189,106], [159,108],[144,111],[125,115]],
        [[157,106], [145,78],[127,60],[111,64], [111,38],[131,17],[157,17], [183,17],[203,38],[203,64], [187,60],[169,78],[157,106]],
    ] } else { [
        [[167,101], [145,75],[169,2],[119,40], [124,5],[174,13],[193,39], [210,62],[192,94],[180,102], [175,101],[171,102],[167,101]],
        [[165,102], [152,43],[115,21],[68,55], [86,18],[140,15],[173,36], [191,47],[207,77],[199,104], [189,102],[181,101],[165,102]],
        [[169,105], [146,56],[77,37],[36,72], [57,23],[109,12],[150,27], [184,39],[195,70],[197,103], [185,103],[180,105],[169,105]],
        [[161,105], [130,57],[73,28],[41,85], [54,30],[100,8],[145,20], [172,28],[192,62],[202,102], [186,104],[176,105],[161,105]],
        [[157,190], [151,111],[124,80],[121,39], [121,23],[141,14],[157,14], [173,14],[193,23],[193,39], [190,80],[163,111],[157,190]],
    ] };
    if reverse {
        // Mirror the resting lean while keeping corresponding roots and handles aligned.
        views[0].reverse();
        views[0][..12].rotate_left(3);
        views[0][12] = views[0][0];
        for p in &mut views[0] {
            p[0] = 314 - p[0];
        }
    }
    // For the leftward turn the sweep passes through an end-on view.
    // Keep the rounded crown intact while the tip crosses from one side to the other.
    let tuft = if reverse {
        #[rustfmt::skip]
        let end_on = if raptor {
            [[117,110],[114,71],[101,51],[105,42],[114,22],[133,21],[150,21],[180,21],[194,68],[188,104],[162,104],[137,110],[117,110]]
        } else {
            [[132,101],[130,81],[113,55],[110,39],[109,24],[128,16],[145,16],[180,16],[180,66],[167,104],[150,101],[141,101],[132,101]]
        };
        interpolate(
            a,
            &[0., 18., 45., 90., 135., 180.],
            &[views[0], end_on, views[1], views[2], views[3], views[4]],
        )
    } else {
        contour(a, &views)
    };
    art.fill(&tuft, &paint);
    art.clip(&tuft);
    let cx = q([157. + 10. * dir, 141., 134., 142., 157.]);
    let bend = (if reverse {
        1. - 2. * ease(a, 0., 45.)
    } else {
        -1.
    }) * (1. - rear);
    art.group(&format!("translate({cx:.3} 0)"), 1.);
    for offset in [-24., 0., 24.] {
        let b = offset + 72. * bend;
        let delta = if !raptor && offset != 0. { 18. } else { 4. };
        let delta = delta
            * if offset < 0. {
                -1.
            } else if offset > 0. {
                1.
            } else {
                -bend
            };
        let path = curve(&[
            [b, 13.],
            [offset + 23. * bend, 29.],
            [offset, 45.],
            [offset * (1. - rear), 112. + 70. * rear],
            [offset + delta, 56.],
            [offset + 32. * bend + delta, 20.],
            [b, 13.],
        ]);
        art.fill(
            &path,
            if raptor {
                "#a21151"
            } else if offset == 0. {
                "#839919"
            } else {
                "#f6eb05"
            },
        );
    }
    art.close();
    art.close();
}
