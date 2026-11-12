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
//! - the face layout breaks: a brow touches an eye or sits over the wrong one, a
//!   lid covers a brow, a sparsely keyed lid turns into a blob mid-blink, the
//!   closed-eye line shows on an open eye, a pupil pokes out of its eye, nostrils,
//!   mouth or cheeks run into the eyes or each other;
//! - the head loses its volume, a colour animates, an emote covers an eye;
//! - the loop does not close;
//! - a character the skill has never seen (renamed accessories, its own emote
//!   names, unusual eyes) is judged by the six reference designs instead of its own
//!   character file;
//! - the declared temperament is ignored: a calm character that moves like an eager
//!   one, a personality sheet with missing or unrelated lines, a teammate with a
//!   hue or silhouette too close to another;
//! - the check itself crashes (a missing eye, malformed keyframes) and the stack trace
//!   replaces the findings it had already collected;
//! - the embedded script is missing from the skill, or the design is not declared;
//! - the app's mascot breaks the same rules, or the app bundles a stale copy of it.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Condvar, Mutex},
};

use rushdino_common::{skills::EMBEDDED_SKILL_FILES, starter_team::STARTER_TEAM};
use serde_json::{json, Value};

const CHECK_WORKERS: usize = 4;
static CHECK_SLOTS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct CheckSlot;

impl CheckSlot {
    fn acquire() -> Self {
        let (active, available) = &CHECK_SLOTS;
        let mut active = active.lock().unwrap();
        while *active == CHECK_WORKERS {
            active = available.wait(active).unwrap();
        }
        *active += 1;
        Self
    }
}

impl Drop for CheckSlot {
    fn drop(&mut self) {
        let (active, available) = &CHECK_SLOTS;
        *active.lock().unwrap() -= 1;
        available.notify_one();
    }
}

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
        .join("../common/templates/avatars")
        .join(format!("{id}.{extension}"))
}

fn fixture(id: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(fixture_path(id, "lottie.json")).unwrap()).unwrap()
}

fn run(bench: &Bench, file: &Path, args: &[&str]) -> (i32, Value) {
    // All avatar tests share the same four-child budget, including both queues.
    let _slot = CheckSlot::acquire();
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

fn run_jobs(bench: &Bench, jobs: &[(PathBuf, Vec<String>)]) -> Vec<(i32, Value)> {
    let pending = Mutex::new(jobs.iter().enumerate());
    let mut results = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..CHECK_WORKERS.min(jobs.len()))
            .map(|_| {
                let pending = &pending;
                scope.spawn(move || {
                    let mut results = Vec::new();
                    loop {
                        let Some((index, (file, args))) = pending.lock().unwrap().next() else {
                            break;
                        };
                        let args: Vec<_> = args.iter().map(String::as_str).collect();
                        results.push((index, run(bench, file, &args)));
                    }
                    results
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>()
    });
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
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

/// Moves `child` inside `parent` so it is drawn above `anchor` (Lottie draws the first item on top).
fn move_above(root: &mut Value, parent: &str, child: &str, anchor: &str) {
    let items = find_mut(root, parent).unwrap()["it"]
        .as_array_mut()
        .unwrap();
    let from = items.iter().position(|i| i["nm"] == child).unwrap();
    let moved = items.remove(from);
    let at = items.iter().position(|i| i["nm"] == anchor).unwrap();
    items.insert(at, moved);
}

/// The first Parasaur crest: drawn over the head, with only a thin wedge of it inside the head.
fn perch_crest(root: &mut Value) {
    let crest = find_mut(root, "crest").unwrap();
    let items = crest["it"].as_array_mut().unwrap();
    let path = items.iter_mut().find(|i| i["ty"] == "sh").unwrap();
    path["ks"]["k"] = json!({
        "c": true,
        "v": [[90,91],[62,61],[28,55],[15,40],[44,21],[106,22],[168,50],[186,70],[180,75],[125,79],[88,104]],
        "i": [[-2,4],[12,6],[11,1],[-2,8],[-15,4],[-21,-4],[-17,-13],[-4,-6],[5,1],[18,-5],[9,-12]],
        "o": [[-7,-13],[-11,-5],[-11,-1],[2,-9],[19,-5],[25,5],[7,6],[2,3],[-19,-3],[-16,5],[-2,-4]]
    });
    move_above(root, "pose", "crest", "head");
}

/// Takes `child` out of `parent` and puts it in `pose`, drawn just above `anchor`.
fn lift_out(root: &mut Value, parent: &str, child: &str, anchor: &str) {
    let items = find_mut(root, parent).unwrap()["it"]
        .as_array_mut()
        .unwrap();
    let from = items.iter().position(|i| i["nm"] == child).unwrap();
    let moved = items.remove(from);
    let items = find_mut(root, "pose").unwrap()["it"]
        .as_array_mut()
        .unwrap();
    let at = items.iter().position(|i| i["nm"] == anchor).unwrap();
    items.insert(at, moved);
}

/// Takes `child` out of its parent and puts it first in `pose`, so it is drawn above everything else.
fn bring_to_top(root: &mut Value, parent: &str, child: &str) {
    let items = find_mut(root, parent).unwrap()["it"]
        .as_array_mut()
        .unwrap();
    let from = items.iter().position(|i| i["nm"] == child).unwrap();
    let moved = items.remove(from);
    find_mut(root, "pose").unwrap()["it"]
        .as_array_mut()
        .unwrap()
        .insert(0, moved);
}

/// Moves a face part by `dx` in its own path, the way a careless redraw would.
fn nudge_path(root: &mut Value, group: &str, dx: f64) {
    let items = find_mut(root, group).unwrap()["it"].as_array_mut().unwrap();
    for item in items.iter_mut().filter(|i| i["ty"] == "sh") {
        for vertex in item["ks"]["k"]["v"].as_array_mut().unwrap() {
            vertex[0] = json!(vertex[0].as_f64().unwrap() + dx);
        }
    }
}

/// Keeps only the rest and first fully closed keys of a lid, the sparse keying that turns a blink into a blob.
fn sparse_blink(root: &mut Value, lid: &str) {
    let items = find_mut(root, lid).unwrap()["it"].as_array_mut().unwrap();
    let keys = items.iter_mut().find(|i| i["ty"] == "sh").unwrap()["ks"]["k"]
        .as_array_mut()
        .unwrap();
    let closed = keys
        .iter()
        .position(|k| {
            let v = k["s"][0]["v"].as_array().unwrap();
            v[0] == v[6] && v[0] != v[3]
        })
        .expect("the lid closes at least once");
    let (first, shut, last) = (
        keys[0].clone(),
        keys[closed].clone(),
        keys.last().unwrap().clone(),
    );
    *keys = vec![first, shut, last];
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
        name: "parasaur crest laid over the head like a hat",
        id: "05-parasaur-violet",
        species: "parasaur",
        mutate: |d| move_above(d, "pose", "crest", "head"),
        expect: &[("S4", "crest")],
    },
    Case {
        name: "parasaur crest perched on the head, the first drawing",
        id: "05-parasaur-violet",
        species: "parasaur",
        mutate: perch_crest,
        expect: &[("S4", "crest"), ("S8", "crest")],
    },
    Case {
        name: "parasaur crest wags against the head",
        id: "05-parasaur-violet",
        species: "parasaur",
        mutate: |d| {
            let tr = transform(d, "crest");
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(30.0, json!([9])),
                    key(60.0, json!([-9])),
                    key(120.0, json!([0])),
                ],
            );
        },
        expect: &[("D10", "crest")],
    },
    Case {
        name: "triceratops horn wiggles on the head",
        id: "02-triceratops-coral",
        species: "triceratops",
        mutate: |d| {
            let tr = transform(d, "horn-left");
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(40.0, json!([10])),
                    key(80.0, json!([-10])),
                    key(120.0, json!([0])),
                ],
            );
        },
        expect: &[("D10", "horn-left")],
    },
    Case {
        name: "triceratops nose horn pulses without changing its area",
        id: "02-triceratops-coral",
        species: "triceratops",
        mutate: |d| {
            let tr = transform(d, "horn-center");
            animate(
                tr,
                "s",
                vec![
                    key(0.0, json!([100, 100])),
                    key(40.0, json!([108, 92])),
                    key(80.0, json!([92, 108])),
                    key(120.0, json!([100, 100])),
                ],
            );
        },
        expect: &[("D10", "horn-center")],
    },
    Case {
        name: "stego with only its raised brow",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| remove_child(d, "face", "brow-left"),
        expect: &[("S1", "brow-left")],
    },
    Case {
        name: "triceratops nose horn stays on the head while the face slides",
        id: "02-triceratops-coral",
        species: "triceratops",
        mutate: |d| lift_out(d, "face", "horn-center", "frill-head"),
        expect: &[("D10", "horn-center")],
    },
    Case {
        name: "triceratops brow horn stays on the head while the face slides",
        id: "02-triceratops-coral",
        species: "triceratops",
        mutate: |d| lift_out(d, "face", "horn-left", "frill-head"),
        expect: &[("D10", "horn-left")],
    },
    Case {
        name: "stego plates ripple like jelly",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| {
            let tr = transform(d, "plate-left");
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(40.0, json!([8])),
                    key(80.0, json!([-8])),
                    key(120.0, json!([0])),
                ],
            );
        },
        expect: &[("D10", "plate-left")],
    },
    Case {
        name: "ankylosaurus bone spike swings",
        id: "06-ankylo-sky",
        species: "ankylo",
        mutate: |d| {
            let tr = transform(d, "cheek-spike-right");
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(40.0, json!([12])),
                    key(80.0, json!([-12])),
                    key(120.0, json!([0])),
                ],
            );
        },
        expect: &[("D10", "cheek-spike-right")],
    },
    Case {
        name: "rex lobe swings further than soft tissue can",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| {
            let tr = transform(d, "crest-left");
            animate(
                tr,
                "r",
                vec![
                    key(0.0, json!([0])),
                    key(30.0, json!([28])),
                    key(60.0, json!([-28])),
                    key(120.0, json!([0])),
                ],
            );
        },
        expect: &[("D11", "crest-left")],
    },
    Case {
        name: "sauropod mouth drifts to the side of its nostrils",
        id: "04-sauropod-gold",
        species: "sauropod",
        mutate: |d| nudge_path(d, "smile", 30.0),
        expect: &[("S11", "smile")],
    },
    Case {
        name: "stego smile outside the face group",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| lift_out(d, "face", "smile", "head"),
        expect: &[("S10", "smile")],
    },
    Case {
        name: "parasaur crest over the eyes",
        id: "05-parasaur-violet",
        species: "parasaur",
        mutate: |d| {
            bring_to_top(d, "pose", "crest");
            shift(d, "crest", 0.0, 70.0);
        },
        expect: &[("D12", "crest")],
    },
    Case {
        name: "rex without its left cheek",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| remove_child(d, "face", "blush-left"),
        expect: &[("S6", "blush-left")],
    },
    Case {
        name: "rex without its left eye",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| remove_child(d, "face", "eye-left"),
        expect: &[("S1", "eye-left")],
    },
    Case {
        name: "rex without its right eye",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| remove_child(d, "face", "eye-right"),
        expect: &[("S1", "eye-right")],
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
    Case {
        name: "stego brow pressed onto the eye",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| shift(d, "brow-left", 0.0, 10.0),
        expect: &[("L1", "brow-left"), ("L4", "lid-left")],
    },
    Case {
        name: "stego brow drawn over the other eye",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| shift(d, "brow-left", 70.0, -4.0),
        expect: &[("L2", "brow-left")],
    },
    Case {
        name: "rex blink keyed only at rest and closed",
        id: "01-rex-indigo",
        species: "rex",
        mutate: |d| sparse_blink(d, "lid-left"),
        expect: &[("L3", "lid-left")],
    },
    Case {
        name: "parasaur closed-eye line on an open eye",
        id: "05-parasaur-violet",
        species: "parasaur",
        mutate: |d| transform(d, "lash-left")["o"] = json!({"a": 0, "k": 100}),
        expect: &[("L5", "lash-left")],
    },
    Case {
        name: "parasaur pupil pokes out of the eye",
        id: "05-parasaur-violet",
        species: "parasaur",
        mutate: |d| shift(d, "pupil-right", 14.0, 0.0),
        expect: &[("L7", "pupil-right")],
    },
    Case {
        name: "stego nostrils pushed into the eyes",
        id: "03-stego-teal",
        species: "stego",
        mutate: |d| shift(d, "nostrils", 0.0, -12.0),
        expect: &[("L8", "nostrils")],
    },
    Case {
        name: "ankylo cheek on the eye",
        id: "06-ankylo-sky",
        species: "ankylo",
        mutate: |d| shift(d, "blush-left", 0.0, -12.0),
        expect: &[("L8", "blush-left")],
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

/// Each starter dinosaur, the Project manager included, is given the temperament its avatar is
/// animated for, so the personality in its prompt and the one on screen are the same.
#[test]
fn starter_teammates_are_animated_for_their_temperament() {
    let bench = bench("starter_team");
    let files = tempfile::tempdir().expect("avatar files");
    let species = [
        "rex",
        "triceratops",
        "stego",
        "sauropod",
        "parasaur",
        "ankylo",
    ];
    for (starter, species) in STARTER_TEAM.iter().zip(species) {
        let lottie = files.path().join(format!("{}.lottie.json", starter.name));
        let svg = files.path().join(format!("{}.svg", starter.name));
        fs::write(&lottie, starter.lottie).unwrap();
        fs::write(&svg, starter.svg).unwrap();
        let (code, report) = run(
            &bench,
            &lottie,
            &[
                "--species",
                species,
                "--svg",
                svg.to_str().unwrap(),
                "--trait",
                starter.temperament,
            ],
        );
        assert_eq!(code, 0, "{}: {report}", starter.name);
        assert!(
            warnings(&report).is_empty() && issues(&report).is_empty(),
            "{} should match {}: {report}",
            starter.name,
            starter.temperament
        );
    }
}

/// Pocket Rex, the app's mascot, is drawn to the same rules as the teammates, and the app plays
/// the same file the generator wrote.
#[test]
fn the_mascot_passes_the_avatar_check_and_ships_in_the_app() {
    let bench = bench("mascot");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mascot = root.join("assets/mascot");
    let lottie = mascot.join("head.lottie.json");
    let spec = mascot.join("character.json");
    let svg = mascot.join("head.svg");
    let (code, report) = run(
        &bench,
        &lottie,
        &[
            "--spec",
            spec.to_str().unwrap(),
            "--svg",
            svg.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{report}");
    assert!(
        warnings(&report).is_empty() && issues(&report).is_empty(),
        "{report}"
    );
    let swift =
        fs::read_to_string(root.join("macos/Sources/RushDinoMac/MascotLottie.swift")).unwrap();
    let source = fs::read_to_string(&lottie).unwrap();
    assert!(
        swift.contains(&format!("#\"{}\"#", source.trim())),
        "MascotLottie.swift is stale; run python3 scripts/mascot-avatar.py"
    );
    fs::write(
        bench.dir.join("report.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
}

#[test]
fn correct_avatars_pass_and_broken_ones_are_named_precisely() {
    let bench = bench("matrix");
    let mut evidence = Vec::new();
    let mut jobs = Vec::new();

    for (id, species, trait_name) in SPECIES {
        let svg = fixture_path(id, "svg");
        let mut args = vec![
            "--species".to_owned(),
            species.to_owned(),
            "--svg".to_owned(),
            svg.to_str().unwrap().to_owned(),
        ];
        if let Some(name) = trait_name {
            args.extend(["--trait".to_owned(), name.to_owned()]);
        }
        jobs.push((fixture_path(id, "lottie.json"), args));
    }
    for (n, case) in CASES.iter().enumerate() {
        let mut data = fixture(case.id);
        (case.mutate)(&mut data);
        let file = bench.dir.join(format!("case-{n:02}.lottie.json"));
        fs::write(&file, data.to_string()).unwrap();
        jobs.push((file, vec!["--species".to_owned(), case.species.to_owned()]));
    }

    let mut results = run_jobs(&bench, &jobs).into_iter();

    for (_, species, _) in SPECIES {
        let (code, report) = results.next().unwrap();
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
        let file = bench.dir.join(format!("case-{n:02}.lottie.json"));
        let (code, report) = results.next().unwrap();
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
            "accessories": [{"re": "^(fin-left|crest-center|crest-right)$", "count": 3, "zone": "top", "layer": "behind", "shade": "darker", "material": "soft"}],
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
        |c| c["body"]["accessories"] = json!([{"re": "^crest-(center|right)$", "count": 2, "zone": "top", "layer": "behind", "material": "soft"}]),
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
fn a_crash_inside_the_check_still_reports_what_it_found() {
    let bench = bench("crash");

    // Frame evaluation fails on a keyframe list that is not a list.
    let mut broken = fixture("01-rex-indigo");
    let head = find_mut(&mut broken, "head").unwrap();
    head["it"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|i| i["ty"] == "tr")
        .unwrap()["p"] = json!({"a": 1, "k": null});
    let mut jobs = vec![(
        write_json(&bench, "malformed", &broken),
        vec!["--species".to_owned(), "rex".to_owned()],
    )];

    // Deleting any single named part must never crash the check.
    let clean = fixture("01-rex-indigo");
    let mut names = Vec::new();
    collect_group_names(&clean["layers"][0]["shapes"], &mut names);
    names.retain(|n| !["canvas-fit", "idle", "body", "pose"].contains(&n.as_str()));
    for (index, name) in names.iter().enumerate() {
        let mut data = clean.clone();
        remove_group(&mut data["layers"][0]["shapes"], name);
        let file = write_json(
            &bench,
            &format!("without-part-{index:02}.lottie.json"),
            &data,
        );
        jobs.push((file, vec!["--species".to_owned(), "rex".to_owned()]));
    }
    let results = run_jobs(&bench, &jobs);
    let evidence: Vec<_> = jobs
        .iter()
        .zip(&results)
        .enumerate()
        .map(|(index, ((file, _), (code, report)))| {
            json!({
                "removedPart": index.checked_sub(1).map(|index| &names[index]),
                "file": file.file_name().unwrap().to_str().unwrap(),
                "exit": code,
                "report": report,
            })
        })
        .collect();
    fs::write(
        bench.dir.join("report.json"),
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .unwrap();

    let (code, report) = &results[0];
    assert_eq!(*code, 1, "a crash is an error, not a pass: {report}");
    assert!(
        issues(report).contains(&("X0".into(), "check".into())),
        "the crash is reported as a finding, not a stack trace: {report}"
    );
    for (name, (_, report)) in names.iter().zip(&results[1..]) {
        assert!(
            report.get("issues").is_some(),
            "deleting '{name}' crashed the check: {report}"
        );
        assert!(
            !issues(report).iter().any(|(id, _)| id == "X0"),
            "deleting '{name}' stopped the check early: {report}"
        );
    }
}

fn collect_group_names(items: &Value, out: &mut Vec<String>) {
    for item in items.as_array().into_iter().flatten() {
        if item["ty"] == "gr" {
            out.push(item["nm"].as_str().unwrap_or_default().to_owned());
            collect_group_names(&item["it"], out);
        }
    }
}

fn remove_group(items: &mut Value, name: &str) -> bool {
    let Some(list) = items.as_array_mut() else {
        return false;
    };
    if let Some(at) = list.iter().position(|i| i["ty"] == "gr" && i["nm"] == name) {
        list.remove(at);
        return true;
    }
    list.iter_mut().any(|i| remove_group(&mut i["it"], name))
}

/// A Parasaurolophus declared in its own character file, with no layer for the crest, so only the
/// geometry can tell that the crest is not grown from the head.
fn parasaur_character() -> Value {
    json!({
        "name": "Para",
        "species": "Para the Parasaurolophus",
        "temperament": {
            "trait": "diligent",
            "signature": "scan",
            "sheet": {
                "rest": "diligent: level brows", "idle": "diligent: even breath",
                "gaze": "diligent: scans", "blink": "diligent: one blink",
                "beat": "diligent: nods", "emote": "diligent: a question mark",
                "followThrough": "diligent: the crest lags"
            }
        },
        "body": {
            "head": "head", "headShape": "round", "hue": 262, "hueTolerance": 20,
            "accessories": [
                {"id": "crest", "zone": "top", "material": "rigid"},
                {"re": "^side-plate-(upper|middle)$", "count": 2, "zone": "side", "material": "soft"}
            ],
            "pairs": [], "face": [], "omit": [], "aspect": [0.85, 1.3]
        },
        "emotes": []
    })
}

#[test]
fn an_accessory_must_grow_from_the_head_not_rest_on_it() {
    let bench = bench("attachment");
    let spec = write_json(&bench, "para.character.json", &parasaur_character());
    let check = |data: &Value| {
        let file = write_json(&bench, "para.lottie.json", data);
        run(&bench, &file, &["--spec", spec.to_str().unwrap()])
    };

    let (code, report) = check(&fixture("05-parasaur-violet"));
    assert_eq!(code, 0, "a crest grown from the head is correct: {report}");
    assert!(
        warnings(&report).iter().all(|(id, _)| id != "S8"),
        "{report}"
    );

    // Big, drawn over the head, little of it inside: a hat laid on top.
    let mut perched = fixture("05-parasaur-violet");
    perch_crest(&mut perched);
    let (code, report) = check(&perched);
    assert_eq!(code, 1, "a perched crest looks detached: {report}");
    assert!(
        issues(&report).contains(&("S8".into(), "crest".into())),
        "{report}"
    );

    // Same size, drawn over the head but buried in it: allowed, but it reads as a hat.
    let mut over = fixture("05-parasaur-violet");
    move_above(&mut over, "pose", "crest", "head");
    let (code, report) = check(&over);
    assert_eq!(
        code, 0,
        "a buried crest drawn over the head is a warning only: {report}"
    );
    assert!(
        warnings(&report).contains(&("S8".into(), "crest".into())),
        "{report}"
    );

    // Lifted until it only just misses the head: close enough to pass the floating and
    // separation checks, far enough to leave a thin channel of background along its base.
    let mut hairline = fixture("01-rex-indigo");
    shift(&mut hairline, "crest-center", 0.0, -29.0);
    let file = write_json(&bench, "hairline.lottie.json", &hairline);
    let (code, report) = run(&bench, &file, &["--species", "rex"]);
    assert_eq!(code, 1, "{report}");
    let found = issues(&report);
    assert!(
        found.contains(&("S8".into(), "crest-center".into())),
        "a hairline gap is named: {report}"
    );
    assert!(
        !found.iter().any(|(id, _)| id == "S3" || id == "D1"),
        "the older checks let this one through, which is why S8 exists: {report}"
    );

    // A shape lifted off the head is a gap, whichever rule names it first.
    let mut lifted = fixture("01-rex-indigo");
    shift(&mut lifted, "crest-center", 0.0, -34.0);
    let file = write_json(&bench, "lifted.lottie.json", &lifted);
    let (code, report) = run(&bench, &file, &["--species", "rex"]);
    assert_eq!(code, 1, "{report}");
    assert!(
        issues(&report)
            .iter()
            .any(|(_, part)| part == "crest-center"),
        "{report}"
    );
}

/// A Stegosaurus declared in its own character file, with no required face parts, so only the
/// brows themselves can show that one is missing.
fn stego_character() -> Value {
    json!({
        "name": "Steg",
        "species": "Steg the Stegosaurus",
        "temperament": {
            "trait": "curious",
            "signature": "tilt-look",
            "sheet": {
                "rest": "curious: one brow raised", "idle": "curious: scanning",
                "gaze": "curious: scanning glances", "blink": "curious: two blinks",
                "beat": "curious: tilt, sniff, lean", "emote": "curious: a question mark",
                "followThrough": "curious: the plates lag"
            }
        },
        "body": {
            "head": "head", "headShape": "bell", "hue": 173, "hueTolerance": 20,
            "accessories": [{"re": "^plate-(left|center|right)$", "count": 3, "zone": "top", "layer": "behind", "material": "rigid"}],
            "pairs": [["plate-left", "plate-right"]], "face": [], "omit": [], "aspect": [1.0, 1.5]
        },
        "emotes": ["question"]
    })
}

#[test]
fn brows_come_in_pairs() {
    let bench = bench("brows");
    let spec = write_json(&bench, "steg.character.json", &stego_character());
    let check = |data: &Value| {
        let file = write_json(&bench, "steg.lottie.json", data);
        run(&bench, &file, &["--spec", spec.to_str().unwrap()])
    };

    let (code, report) = check(&fixture("03-stego-teal"));
    assert_eq!(
        code, 0,
        "a raised brow over a resting one is correct: {report}"
    );

    for (kept, dropped) in [("brow-right", "brow-left"), ("brow-left", "brow-right")] {
        let mut data = fixture("03-stego-teal");
        remove_child(&mut data, "face", dropped);
        let (code, report) = check(&data);
        assert_eq!(code, 1, "only {kept} looks like a missing brow: {report}");
        assert!(
            issues(&report).contains(&("S6".into(), dropped.into())),
            "{dropped} is named: {report}"
        );
    }

    // A face without brows is missing them, unless the design says it has none.
    let mut bare = fixture("03-stego-teal");
    remove_child(&mut bare, "face", "brow-left");
    remove_child(&mut bare, "face", "brow-right");
    let (code, report) = check(&bare);
    assert_eq!(code, 1, "a face without brows is missing them: {report}");
    for brow in ["brow-left", "brow-right"] {
        assert!(
            issues(&report).contains(&("S1".into(), brow.into())),
            "{brow} is named: {report}"
        );
    }
    let mut browless = stego_character();
    browless["body"]["omit"] = json!(["brow-left", "brow-right"]);
    let spec = write_json(&bench, "browless.character.json", &browless);
    let file = write_json(&bench, "steg.lottie.json", &bare);
    let (code, report) = run(&bench, &file, &["--spec", spec.to_str().unwrap()]);
    assert_eq!(code, 0, "a design that omits its brows passes: {report}");
}

#[test]
fn every_accessory_declares_what_it_is_made_of() {
    let bench = bench("material");
    let mut declared = parasaur_character();
    let spec = write_json(&bench, "declared.character.json", &declared);
    let file = write_json(&bench, "para.lottie.json", &fixture("05-parasaur-violet"));
    let (code, report) = run(&bench, &file, &["--spec", spec.to_str().unwrap()]);
    assert_eq!(code, 0, "declared materials pass: {report}");

    declared["body"]["accessories"][0]
        .as_object_mut()
        .unwrap()
        .remove("material");
    let spec = write_json(&bench, "undeclared.character.json", &declared);
    let (code, report) = run(&bench, &file, &["--spec", spec.to_str().unwrap()]);
    assert_eq!(
        code, 1,
        "an undeclared material says nothing about motion: {report}"
    );
    assert!(
        issues(&report).contains(&("S9".into(), "crest".into())),
        "{report}"
    );

    // The old `rigid: true` still counts as a material.
    declared["body"]["accessories"][0]["rigid"] = json!(true);
    let spec = write_json(&bench, "rigid.character.json", &declared);
    let (code, report) = run(&bench, &file, &["--spec", spec.to_str().unwrap()]);
    assert_eq!(code, 0, "{report}");
}
