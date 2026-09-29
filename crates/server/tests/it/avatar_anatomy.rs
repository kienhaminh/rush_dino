//! The avatar skill's anatomy checker, run the way an agent runs it: the
//! embedded script under `node`, on real Lottie avatars and on copies broken in
//! the ways an agent breaks them. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/avatar_anatomy/<test>/`; `matrix/report.json` lists every case.
//!
//! Failure modes this guards:
//! - a correct avatar is rejected (a false alarm teaches agents to ignore the check);
//! - a crest, horn, plate or spike leaves the body, slides along it, or jumps
//!   while the avatar moves, or sits off the head at rest;
//! - a feature is wrong: missing, on the wrong side, in the wrong layer, the
//!   wrong colour, or the wrong count for its species;
//! - eyes drift off the head or level, a pupil leaves its eye, a face part
//!   leaves the head, an eye is squashed to a slit instead of covered by a lid;
//! - the head loses its volume, a colour animates, an emote covers an eye;
//! - the loop does not close;
//! - a character the skill has never seen (renamed accessories, its own emote
//!   names, unusual eyes) is judged by the six reference designs instead of its own
//!   character file;
//! - the declared temperament is ignored: a calm character that moves like an eager
//!   one, a personality sheet with missing or unrelated lines, a teammate with a
//!   hue or silhouette too close to another;
//! - the embedded script is missing from the skill, or the design is not declared.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use rushdino_common::skills::EMBEDDED_SKILL_FILES;
use serde_json::{json, Value};

const SPECIES: [(&str, &str, Option<&str>); 6] = [
    ("01-rex-indigo", "rex", Some("hăng hái")),
    ("02-triceratops-coral", "triceratops", None),
    ("03-stego-teal", "stego", Some("tò mò")),
    ("04-sauropod-gold", "sauropod", Some("mơ màng")),
    ("05-parasaur-violet", "parasaur", Some("chăm chỉ")),
    ("06-ankylo-sky", "ankylo", Some("hăng hái")),
];

struct Bench {
    dir: PathBuf,
    script: PathBuf,
}

fn bench(name: &str) -> Bench {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("avatar_anatomy")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (_, content) = EMBEDDED_SKILL_FILES
        .iter()
        .find(|(path, _)| *path == "avatar/scripts/anatomy_check.mjs")
        .expect("the avatar skill ships its anatomy checker");
    let script = dir.join("anatomy_check.mjs");
    fs::write(&script, content).unwrap();
    Bench { dir, script }
}

fn fixture_path(id: &str, extension: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/avatar")
        .join(format!("{id}.{extension}"))
}

fn fixture(id: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(fixture_path(id, "lottie.json")).unwrap()).unwrap()
}

fn run(bench: &Bench, file: &Path, args: &[&str]) -> (i32, Value) {
    let output = Command::new("node")
        .arg(&bench.script)
        .arg(file)
        .args(args)
        .arg("--json")
        .output()
        .expect("node runs the anatomy checker; install Node 18 or newer to run this test");
    let code = output.status.code().unwrap_or(-1);
    let text = String::from_utf8_lossy(&output.stdout);
    let report = serde_json::from_str(&text)
        .unwrap_or_else(|_| json!({"unreadable": String::from_utf8_lossy(&output.stderr)}));
    (code, report)
}

fn path_to(node: &Value, name: &str) -> Option<Vec<String>> {
    if node["ty"] == "gr" && node["nm"] == name {
        return Some(Vec::new());
    }
    let children: Vec<(String, &Value)> = match node {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
        _ => return None,
    };
    children.into_iter().find_map(|(key, child)| {
        path_to(child, name).map(|mut rest| {
            rest.insert(0, key);
            rest
        })
    })
}

fn find_mut<'a>(root: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    let path = path_to(root, name)?;
    let mut node = root;
    for step in path {
        node = match node {
            Value::Array(items) => &mut items[step.parse::<usize>().unwrap()],
            Value::Object(map) => map.get_mut(&step).unwrap(),
            _ => unreachable!(),
        };
    }
    Some(node)
}

fn transform<'a>(root: &'a mut Value, name: &str) -> &'a mut Value {
    find_mut(root, name)
        .unwrap_or_else(|| panic!("no group {name}"))
        .get_mut("it")
        .and_then(Value::as_array_mut)
        .and_then(|items| items.iter_mut().find(|i| i["ty"] == "tr"))
        .expect("group has a transform")
}

fn key(t: f64, s: Value) -> Value {
    json!({"t": t, "s": s, "o": {"x": 0.167, "y": 0.167}, "i": {"x": 0.833, "y": 0.833}})
}

fn animate(tr: &mut Value, property: &str, keys: Vec<Value>) {
    tr[property] = json!({"a": 1, "k": keys});
}

fn pivot(tr: &Value) -> (f64, f64) {
    let k = &tr["a"]["k"];
    (k[0].as_f64().unwrap(), k[1].as_f64().unwrap())
}

/// Moves a group by a fixed amount for the whole loop.
fn shift(root: &mut Value, name: &str, dx: f64, dy: f64) {
    let tr = transform(root, name);
    let (x, y) = pivot(tr);
    tr["p"] = json!({"a": 0, "k": [x + dx, y + dy]});
}

/// Adds one excursion to a group's position: rest, out and back, rest.
fn excursion(root: &mut Value, name: &str, dx: f64, dy: f64, frames: (f64, f64, f64)) {
    let tr = transform(root, name);
    let (x, y) = pivot(tr);
    animate(
        tr,
        "p",
        vec![
            key(0.0, json!([x, y])),
            key(frames.0, json!([x, y])),
            key(frames.1, json!([x + dx, y + dy])),
            key(frames.2, json!([x, y])),
            json!({"t": 120, "s": [x, y]}),
        ],
    );
}

fn remove_child(root: &mut Value, parent: &str, child: &str) {
    let items = find_mut(root, parent).unwrap()["it"]
        .as_array_mut()
        .unwrap();
    items.retain(|i| i["nm"] != child);
}

type Mutation = fn(&mut Value);

struct Case {
    name: &'static str,
    id: &'static str,
    species: &'static str,
    mutate: Mutation,
    expect: &'static [(&'static str, &'static str)],
}

const CASES: &[Case] = &[
    Case {
        name: "crest flies off during the hop",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| excursion(d, "crest-left", -70.0, -60.0, (28.0, 34.0, 44.0)),
        expect: &[("D1", "crest-left")],
    },
    Case {
        name: "crest pivots at the far tip and swings away",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let tr = transform(d, "crest-left");
            tr["a"] = json!({"a": 0, "k": [250, 250]});
            tr["p"] = json!({"a": 0, "k": [250, 250]});
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(30.0, json!([25])),
                    key(60.0, json!([0])),
                    json!({"t": 120, "s": [0]}),
                ],
            );
        },
        expect: &[("D1", "crest-left")],
    },
    Case {
        name: "crest sits away from the head at rest",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| shift(d, "crest-right", 60.0, -40.0),
        expect: &[("S3", "crest-right")],
    },
    Case {
        name: "horn teleports for one frame",
        id: "02-triceratops-coral",
        species: "triceratops",
        mutate: |d| {
            let tr = transform(d, "horn-left");
            let (x, y) = pivot(tr);
            animate(
                tr,
                "p",
                vec![
                    key(0.0, json!([x, y])),
                    key(40.0, json!([x, y])),
                    key(41.0, json!([x + 45.0, y])),
                    key(44.0, json!([x, y])),
                    json!({"t": 120, "s": [x, y]}),
                ],
            );
        },
        expect: &[("D1", "horn-left")],
    },
    Case {
        name: "stegosaurus plate drops off the back",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| excursion(d, "plate-center", 0.0, 90.0, (10.0, 30.0, 60.0)),
        expect: &[("D1", "plate-center")],
    },
    Case {
        name: "spike detaches during a nod",
        id: "06-ankylo-sky",
        species: "ankylo",
        mutate: |d| excursion(d, "cheek-spike-right", 55.0, 30.0, (18.0, 24.0, 40.0)),
        expect: &[("D1", "cheek-spike-right")],
    },
    Case {
        name: "eye slides off the head",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| excursion(d, "eye-left", -120.0, 0.0, (10.0, 40.0, 60.0)),
        expect: &[("D2", "eye-left")],
    },
    Case {
        name: "pupil escapes its eye",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| excursion(d, "pupil-left", 40.0, 0.0, (10.0, 30.0, 60.0)),
        expect: &[("D2", "pupil-left")],
    },
    Case {
        name: "smile moves below the chin",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| shift(d, "smile", 0.0, 90.0),
        expect: &[("D2", "smile")],
    },
    Case {
        name: "eyes at different heights",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| shift(d, "eye-right", 0.0, 25.0),
        expect: &[("S6", "eyes")],
    },
    Case {
        name: "eyes too far apart",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| shift(d, "eye-right", 60.0, 0.0),
        expect: &[("S6", "eyes")],
    },
    Case {
        name: "eyes sit near the chin",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            shift(d, "eye-left", 0.0, 55.0);
            shift(d, "eye-right", 0.0, 55.0);
        },
        expect: &[("S6", "eyes")],
    },
    Case {
        name: "nostrils missing",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let face = find_mut(d, "face").unwrap()["it"].as_array_mut().unwrap();
            face.retain(|i| i["nm"] != "nostrils");
        },
        expect: &[("S1", "nostrils")],
    },
    Case {
        name: "eye squashed to a slit instead of a lid",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| {
            let tr = transform(d, "eye-left");
            animate(
                tr,
                "s",
                vec![
                    key(0.0, json!([100, 100])),
                    key(70.0, json!([100, 100])),
                    key(72.0, json!([100, 8])),
                    key(76.0, json!([100, 100])),
                    json!({"t": 120, "s": [100, 100]}),
                ],
            );
        },
        expect: &[("D6", "eye-left")],
    },
    Case {
        name: "rex painted green",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let head = find_mut(d, "head").unwrap()["it"].as_array_mut().unwrap();
            head.iter_mut().find(|i| i["ty"] == "fl").unwrap()["c"]["k"] =
                json!([0.1, 0.8, 0.3, 1]);
        },
        expect: &[("S2", "head")],
    },
    Case {
        name: "rex without its centre lobe",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| remove_child(d, "crest", "crest-center"),
        expect: &[("S2", "^crest-(left|center|right)$")],
    },
    Case {
        name: "rex with a stegosaurus plate",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let clone = {
                let mut c = find_mut(d, "crest-left").unwrap().clone();
                c["nm"] = json!("plate-left");
                c
            };
            find_mut(d, "crest").unwrap()["it"]
                .as_array_mut()
                .unwrap()
                .insert(0, clone);
        },
        expect: &[("S2", "plate-left")],
    },
    Case {
        name: "triceratops checked as a stegosaurus",
        id: "02-triceratops-coral",
        species: "stego",
        mutate: |_| {},
        expect: &[("S2", "^plate-(left|center|right)$"), ("S2", "horn-left")],
    },
    Case {
        name: "sauropod checked as a rex",
        id: "04-sauropod-gold",
        species: "rex",
        mutate: |_| {},
        expect: &[("S2", "head")],
    },
    Case {
        name: "head loses its volume",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let tr = transform(d, "body");
            animate(
                tr,
                "s",
                vec![
                    key(0.0, json!([100, 100])),
                    key(30.0, json!([140, 140])),
                    key(60.0, json!([100, 100])),
                    json!({"t": 120, "s": [100, 100]}),
                ],
            );
        },
        expect: &[("D4", "head")],
    },
    Case {
        name: "emote covers an eye",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let tr = transform(d, "star-a");
            tr["a"] = json!({"a": 0, "k": [44, 56]});
            animate(
                tr,
                "p",
                vec![
                    key(0.0, json!([44, 56])),
                    key(30.0, json!([96, 129])),
                    key(40.0, json!([96, 129])),
                    key(50.0, json!([44, 56])),
                    json!({"t": 120, "s": [44, 56]}),
                ],
            );
            animate(
                tr,
                "s",
                vec![
                    key(0.0, json!([0, 0])),
                    key(30.0, json!([100, 100])),
                    key(45.0, json!([100, 100])),
                    key(50.0, json!([0, 0])),
                    json!({"t": 120, "s": [0, 0]}),
                ],
            );
            tr["o"] = json!({"a": 0, "k": 100});
        },
        expect: &[("D7", "star-a")],
    },
    Case {
        name: "colour animates",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let head = find_mut(d, "head").unwrap()["it"].as_array_mut().unwrap();
            let fl = head.iter_mut().find(|i| i["ty"] == "fl").unwrap();
            fl["c"] = json!({"a": 1, "k": [key(0.0, json!([0.39, 0.4, 0.94, 1])), key(60.0, json!([1, 0, 0, 1])), json!({"t": 120, "s": [0.39, 0.4, 0.94, 1]})]});
        },
        expect: &[("F3", "head")],
    },
    Case {
        name: "loop does not close",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let tr = transform(d, "pose");
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(60.0, json!([8])),
                    json!({"t": 120, "s": [6]}),
                ],
            );
        },
        expect: &[("F4", "pose.r")],
    },
];

fn issues(report: &Value) -> Vec<(String, String)> {
    report["issues"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|i| i["severity"] == "error")
                .map(|i| {
                    (
                        i["id"].as_str().unwrap().to_owned(),
                        i["part"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn warnings(report: &Value) -> Vec<(String, String)> {
    report["issues"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|i| i["severity"] == "warn")
                .map(|i| {
                    (
                        i["id"].as_str().unwrap().to_owned(),
                        i["part"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn correct_avatars_pass_and_broken_ones_are_named_precisely() {
    let bench = bench("matrix");
    let mut evidence = Vec::new();

    for (id, species, trait_name) in SPECIES {
        let svg = fixture_path(id, "svg");
        let mut args = vec!["--species", species, "--svg", svg.to_str().unwrap()];
        if let Some(name) = trait_name {
            args.extend(["--trait", name]);
        }
        let (code, report) = run(&bench, &fixture_path(id, "lottie.json"), &args);
        evidence.push(json!({"case": format!("clean {species}"), "exit": code, "errors": issues(&report), "warnings": warnings(&report)}));
        assert_eq!(
            code, 0,
            "{species} is a correct avatar but was rejected: {report}"
        );
        assert!(issues(&report).is_empty(), "{species}: {report}");
        assert!(
            warnings(&report).is_empty(),
            "{species} should match its own temperament: {report}"
        );
    }

    for (n, case) in CASES.iter().enumerate() {
        let mut data = fixture(case.id);
        (case.mutate)(&mut data);
        let file = bench.dir.join(format!("case-{n:02}.lottie.json"));
        fs::write(&file, data.to_string()).unwrap();
        let (code, report) = run(&bench, &file, &["--species", case.species]);
        let found = issues(&report);
        evidence.push(json!({"case": case.name, "file": file.file_name().unwrap().to_str(), "exit": code, "errors": found}));
        assert_eq!(code, 1, "'{}' should fail the check: {report}", case.name);
        for (code, part) in case.expect {
            assert!(
                found.iter().any(|(c, p)| c == code && p == part),
                "'{}' should report {code} on {part}; got {found:?}",
                case.name
            );
        }
    }

    fs::write(
        bench.dir.join("report.json"),
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .unwrap();
}

/// A character file for the Rex drawing, renamed and redeclared the way a new design would be.
fn character(trait_name: &str, mutate: impl FnOnce(&mut Value)) -> Value {
    let sheet: Value = [
        "rest",
        "idle",
        "gaze",
        "blink",
        "beat",
        "emote",
        "followThrough",
    ]
    .iter()
    .map(|k| {
        (
            k.to_string(),
            json!(format!("{k}: shows the {trait_name} temperament")),
        )
    })
    .collect::<serde_json::Map<_, _>>()
    .into();
    let mut value = json!({
        "name": "Pip",
        "species": "pip the fin-back",
        "body": {
            "head": "head", "headShape": "bell", "hue": 239, "hueTolerance": 20,
            "accessories": [{"re": "^(fin-left|crest-center|crest-right)$", "count": 3, "zone": "top", "layer": "behind", "shade": "darker"}],
            "pairs": [["fin-left", "crest-right"]]
        },
        "temperament": {"trait": trait_name, "signature": "hop-greet", "sheet": sheet},
        "emotes": ["sweat-drop"]
    });
    mutate(&mut value);
    value
}

fn write_json(bench: &Bench, name: &str, value: &Value) -> PathBuf {
    let path = bench.dir.join(name);
    fs::write(&path, value.to_string()).unwrap();
    path
}

/// The Rex drawing with its left lobe renamed, so no reference design applies.
fn finned_rex() -> Value {
    let mut data = fixture("01-rex-indigo");
    find_mut(&mut data, "crest-left").unwrap()["nm"] = json!("fin-left");
    data
}

fn run_spec(bench: &Bench, data: &Value, character: &Value, extra: &[&str]) -> (i32, Value) {
    let lottie = write_json(bench, "custom.lottie.json", data);
    let spec = write_json(bench, "pip.character.json", character);
    let mut args = vec!["--spec", spec.to_str().unwrap()];
    args.extend_from_slice(extra);
    run(bench, &lottie, &args)
}

#[test]
fn an_unfamiliar_character_is_judged_by_its_own_character_file() {
    let bench = bench("character");
    let (code, report) = run_spec(&bench, &finned_rex(), &character("eager", |_| {}), &[]);
    assert_eq!(code, 0, "a well-formed new design was rejected: {report}");
    assert!(
        issues(&report).is_empty() && warnings(&report).is_empty(),
        "{report}"
    );

    // A declared accessory that is not in the vocabulary still gets attachment checks.
    let mut detached = finned_rex();
    excursion(&mut detached, "fin-left", -70.0, -60.0, (28.0, 34.0, 44.0));
    let (code, report) = run_spec(&bench, &detached, &character("eager", |_| {}), &[]);
    assert_eq!(code, 1, "{report}");
    assert!(
        issues(&report).contains(&("D1".into(), "fin-left".into())),
        "{report}"
    );

    // An accessory the character file never declared is refused instead of silently skipped.
    let undeclared = character(
        "eager",
        |c| {
            c["body"]["accessories"] = json!([{"re": "^crest-(center|right)$", "count": 2, "zone": "top", "layer": "behind"}])
        },
    );
    let (code, report) = run_spec(&bench, &finned_rex(), &undeclared, &[]);
    assert_eq!(code, 1, "{report}");
    assert!(
        issues(&report).contains(&("S2".into(), "fin-left".into())),
        "{report}"
    );

    // A body that is the wrong colour for its declared hue.
    let green = character("eager", |c| c["body"]["hue"] = json!(130));
    let (_, report) = run_spec(&bench, &finned_rex(), &green, &[]);
    assert!(
        issues(&report).contains(&("S2".into(), "head".into())),
        "{report}"
    );
}

#[test]
fn declared_emotes_and_eye_geometry_are_honoured() {
    let bench = bench("emotes_and_eyes");
    // An emote with its own name is checked when declared, and by prefix without a declaration.
    for (name, declared) in [("sweat-drop", true), ("emote-sweat", false)] {
        let mut data = finned_rex();
        find_mut(&mut data, "star-a").unwrap()["nm"] = json!(name);
        let tr = transform(&mut data, name);
        tr["a"] = json!({"a": 0, "k": [44, 56]});
        animate(
            tr,
            "p",
            vec![
                key(0.0, json!([44, 56])),
                key(30.0, json!([96, 129])),
                key(40.0, json!([96, 129])),
                key(50.0, json!([44, 56])),
                json!({"t": 120, "s": [44, 56]}),
            ],
        );
        animate(
            tr,
            "s",
            vec![
                key(0.0, json!([0, 0])),
                key(30.0, json!([100, 100])),
                key(45.0, json!([100, 100])),
                key(50.0, json!([0, 0])),
                json!({"t": 120, "s": [0, 0]}),
            ],
        );
        tr["o"] = json!({"a": 0, "k": 100});
        let c = character("eager", |c| {
            if !declared {
                c["emotes"] = json!([]);
            }
        });
        let (code, report) = run_spec(&bench, &data, &c, &[]);
        assert_eq!(code, 1, "{name}: {report}");
        assert!(
            issues(&report).contains(&("D7".into(), name.into())),
            "{name}: {report}"
        );
    }

    // Eyes low on the head fail the default row, and pass when the design declares it.
    let mut low = finned_rex();
    shift(&mut low, "eye-left", 0.0, 55.0);
    shift(&mut low, "eye-right", 0.0, 55.0);
    let (code, report) = run_spec(&bench, &low, &character("eager", |_| {}), &[]);
    assert_eq!(code, 1, "{report}");
    assert!(
        issues(&report).contains(&("S6".into(), "eyes".into())),
        "{report}"
    );
    let declared = character("eager", |c| {
        c["body"]["eyes"] = json!({"row": [0.28, 0.85]})
    });
    let (_, report) = run_spec(&bench, &low, &declared, &[]);
    assert!(
        !issues(&report).contains(&("S6".into(), "eyes".into())),
        "{report}"
    );
}

#[test]
fn motion_is_compared_with_the_declared_temperament() {
    let bench = bench("temperament");
    let dials = |trait_name: &str| {
        let (code, report) = run_spec(&bench, &finned_rex(), &character(trait_name, |_| {}), &[]);
        assert_eq!(code, 0, "temperament findings are warnings: {report}");
        warnings(&report)
            .into_iter()
            .filter(|(id, _)| id == "P1")
            .map(|(_, dial)| dial)
            .collect::<Vec<_>>()
    };
    assert!(
        dials("hăng hái").is_empty(),
        "Rex moves like an eager character"
    );
    assert!(
        dials("eager").is_empty(),
        "English and Vietnamese names are the same trait"
    );
    let calm = dials("điềm tĩnh");
    assert!(
        calm.contains(&"meanSpeed".to_string()) && calm.contains(&"travelMax".to_string()),
        "an eager mover declared calm: {calm:?}"
    );
    let stern = dials("nghiêm túc");
    assert!(
        stern.contains(&"mouthCurve".to_string()),
        "a smiling face declared stern: {stern:?}"
    );

    // A trait outside the table needs its own bands.
    let (_, report) = run_spec(&bench, &finned_rex(), &character("pompous", |_| {}), &[]);
    assert!(
        warnings(&report).contains(&("P0".into(), "temperament".into())),
        "{report}"
    );
    let own = character("pompous", |c| {
        c["temperament"]["bands"] = json!({"meanSpeed": [0.05, 0.2]})
    });
    let (_, report) = run_spec(&bench, &finned_rex(), &own, &[]);
    assert!(
        warnings(&report).contains(&("P1".into(), "meanSpeed".into())),
        "{report}"
    );
}

#[test]
fn the_personality_sheet_must_be_complete_and_name_the_trait() {
    let bench = bench("sheet");
    let (code, report) = run_spec(
        &bench,
        &finned_rex(),
        &character("eager", |c| {
            c["temperament"]["sheet"]
                .as_object_mut()
                .unwrap()
                .remove("blink");
        }),
        &[],
    );
    assert_eq!(code, 1, "{report}");
    assert!(
        issues(&report).contains(&("P0".into(), "temperament.sheet".into())),
        "{report}"
    );

    let vague = character("eager", |c| {
        c["temperament"]["sheet"]["idle"] = json!("breathes slowly")
    });
    let (code, report) = run_spec(&bench, &finned_rex(), &vague, &[]);
    assert_eq!(code, 0, "{report}");
    assert!(
        warnings(&report).contains(&("P0".into(), "temperament.sheet".into())),
        "{report}"
    );

    let none = character("eager", |c| {
        c.as_object_mut().unwrap().remove("temperament");
    });
    let (code, report) = run_spec(&bench, &finned_rex(), &none, &[]);
    assert_eq!(code, 1, "{report}");
    assert!(
        issues(&report).contains(&("P0".into(), "temperament".into())),
        "{report}"
    );
}

#[test]
fn teammates_must_differ_in_hue_and_silhouette() {
    let bench = bench("team");
    let team = bench.dir.join("team");
    fs::create_dir_all(&team).unwrap();
    let mate = |hue: u32| {
        json!({"name": "Boi", "body": {"hue": hue, "headShape": "wide", "accessories": [{"id": "horn-left"}]},
        "temperament": {"trait": "grumpy", "signature": "brow-wipe"}})
    };
    fs::write(team.join("boi.character.json"), mate(250).to_string()).unwrap();
    let (_, report) = run_spec(
        &bench,
        &finned_rex(),
        &character("eager", |_| {}),
        &["--team", team.to_str().unwrap()],
    );
    assert!(
        issues(&report).contains(&("S7".into(), "hue".into())),
        "hue 239 against 250: {report}"
    );

    fs::write(team.join("boi.character.json"), mate(100).to_string()).unwrap();
    let (_, report) = run_spec(
        &bench,
        &finned_rex(),
        &character("eager", |_| {}),
        &["--team", team.to_str().unwrap()],
    );
    assert!(
        !issues(&report).contains(&("S7".into(), "hue".into())),
        "hue 239 against 100: {report}"
    );

    let twin = json!({"name": "Twin", "body": {"hue": 100, "headShape": "bell", "accessories": [{"re": "^(fin-left|crest-center|crest-right)$", "count": 3}]},
        "temperament": {"trait": "eager", "signature": "hop-greet"}});
    fs::write(team.join("twin.character.json"), twin.to_string()).unwrap();
    let (_, report) = run_spec(
        &bench,
        &finned_rex(),
        &character("eager", |_| {}),
        &["--team", team.to_str().unwrap()],
    );
    let found = warnings(&report);
    assert!(
        found.contains(&("P0".into(), "temperament.signature".into())),
        "the same signature beat: {report}"
    );
}

#[test]
fn usage_errors_exit_2_and_the_design_must_be_declared() {
    let bench = bench("usage");
    let file = fixture_path("03-stego-teal", "lottie.json");
    let (code, report) = run(&bench, &file, &["--species", "velociraptor"]);
    assert_eq!(code, 2, "{report}");
    let (code, report) = run(
        &bench,
        &fixture_path("03-stego-teal", "svg"),
        &["--species", "stego"],
    );
    assert_eq!(code, 2, "{report}");
    let (code, report) = run(&bench, &file, &[]);
    assert_eq!(
        code, 2,
        "an avatar with no declared design is not guessed at: {report}"
    );
}

fn parse_range(text: &str) -> [f64; 2] {
    let split = text[1..]
        .find('-')
        .map(|i| i + 1)
        .expect("a range has two ends");
    [
        text[..split].parse().unwrap(),
        text[split + 1..].parse().unwrap(),
    ]
}

#[test]
fn the_documented_temperament_bands_are_the_ones_the_check_enforces() {
    let bench = bench("bands");
    let output = Command::new("node")
        .arg(&bench.script)
        .arg("--traits")
        .output()
        .expect("node runs");
    let table: Value = serde_json::from_slice(&output.stdout).expect("--traits prints JSON");
    let (_, doc) = EMBEDDED_SKILL_FILES
        .iter()
        .find(|(path, _)| *path == "avatar/references/temperament.md")
        .expect("the temperament reference ships");

    let mut documented = std::collections::BTreeMap::new();
    let mut current = None;
    for line in doc.lines() {
        if let Some(head) = line.strip_prefix("**").filter(|l| l.contains(" - ")) {
            let id = head
                .split(" - ")
                .nth(1)
                .unwrap()
                .split(".**")
                .next()
                .unwrap();
            current = Some(id.replace('-', ""));
        } else if let (Some(id), Some(rest)) = (&current, line.trim().strip_prefix("- Checked: ")) {
            let bands: std::collections::BTreeMap<String, [f64; 2]> = rest
                .trim_end_matches('.')
                .split(", ")
                .map(|item| {
                    let (name, range) = item.split_once(' ').unwrap();
                    (name.to_owned(), parse_range(range))
                })
                .collect();
            documented.insert(id.clone(), bands);
        }
    }

    let enforced: std::collections::BTreeMap<String, std::collections::BTreeMap<String, [f64; 2]>> =
        table
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, bands)| {
                (
                    id.clone(),
                    bands
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| (k.clone(), [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()]))
                        .collect(),
                )
            })
            .collect();
    assert_eq!(
        documented.len(),
        10,
        "every trait is documented: {:?}",
        documented.keys()
    );
    assert_eq!(
        documented, enforced,
        "the reference and the script disagree about the bands"
    );
}

#[test]
fn the_avatar_must_carry_the_trait_the_agent_was_assigned() {
    let bench = bench("assigned");
    let check = |trait_name: &str, secondary: Option<&str>, assigned: &str| {
        let c = character(trait_name, |c| {
            if let Some(second) = secondary {
                c["temperament"]["secondary"] = json!(second);
            }
        });
        let (_, report) = run_spec(&bench, &finned_rex(), &c, &["--assigned", assigned]);
        report
    };
    let report = check("eager", None, "hăng hái");
    assert!(
        issues(&report).is_empty() && warnings(&report).is_empty(),
        "spelling differs, trait does not: {report}"
    );
    let report = check("eager", Some("curious"), "hăng hái, tò mò");
    assert!(
        issues(&report).is_empty() && warnings(&report).is_empty(),
        "{report}"
    );

    let report = check("eager", None, "grumpy");
    assert!(
        issues(&report).contains(&("P0".into(), "temperament".into())),
        "a different personality than the agent's: {report}"
    );
    let report = check("eager", Some("shy"), "eager, curious");
    assert!(
        warnings(&report).contains(&("P0".into(), "temperament".into())),
        "a different secondary trait: {report}"
    );
}

#[test]
fn the_vocabulary_agents_are_given_matches_the_one_the_avatar_checks() {
    let bench = bench("vocabulary");
    let output = Command::new("node")
        .arg(&bench.script)
        .arg("--traits")
        .output()
        .expect("node runs");
    let table: Value = serde_json::from_slice(&output.stdout).unwrap();
    let checked: std::collections::BTreeSet<String> =
        table.as_object().unwrap().keys().cloned().collect();

    let assigned: std::collections::BTreeSet<String> = rushdino_agent::DEFAULT_TEMPERAMENTS
        .iter()
        .map(|t| t.replace('-', ""))
        .collect();
    assert_eq!(
        assigned, checked,
        "the traits an agent can be given by default are the traits that are checked"
    );

    let (_, guide) = EMBEDDED_SKILL_FILES
        .iter()
        .find(|(path, _)| *path == "agent-generator/SKILL.md")
        .expect("agent-generator ships");
    let mut listed = std::collections::BTreeSet::new();
    for line in guide.lines() {
        let Some(rest) = line.strip_prefix("- `") else {
            continue;
        };
        let Some((id, after)) = rest.split_once("` (") else {
            continue;
        };
        let Some((vietnamese, _)) = after.split_once("):") else {
            continue;
        };
        let resolve = |name: &str| {
            let out = Command::new("node")
                .arg(&bench.script)
                .args(["--resolve", name])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        assert_eq!(
            resolve(id),
            id.replace('-', ""),
            "{id} is a trait the checker knows"
        );
        assert_eq!(
            resolve(vietnamese),
            id.replace('-', ""),
            "{vietnamese} names {id}"
        );
        listed.insert(id.replace('-', ""));
    }
    assert_eq!(
        listed, checked,
        "agent-generator describes every trait the checker knows"
    );
}
